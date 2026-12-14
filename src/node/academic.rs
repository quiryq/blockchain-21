//! Исправления оценок (преподаватель + офис регистратора), домашние задания и сдачи
//! с отметкой времени, перенос студента на новый телефон.

use std::sync::Arc;

use axum::Router;
use axum::extract::{Extension, Json, Path, State};
use axum::routing::{get, post};
use rand::Rng;
use serde::Deserialize;
use serde_json::{Value, json};

use super::Node;
use super::api::{ApiError, ApiResult, bad_request, internal};
use super::cabinet::Me;
use crate::keys::is_valid_public_key;
use crate::storage::CorrectionRequest;
use crate::time::unix_now;
use crate::transaction::{SemesterPart, Transaction, TxPayload, correction_message, is_hex_hash};

pub fn routes() -> Router<Arc<Node>> {
    Router::new().route("/api/submit", post(submit))
}

pub fn admin_routes() -> Router<Arc<Node>> {
    Router::new()
        .route("/api/admin/corrections", get(corrections).post(propose_correction))
        .route("/api/admin/corrections/{id}/approve", post(approve_correction))
        .route("/api/admin/corrections/{id}/reject", post(reject_correction))
        .route("/api/admin/assignments", get(assignments).post(create_assignment))
        .route("/api/admin/assignments/check", post(check_file))
        .route("/api/admin/students/{key}/migrate", post(migrate))
}

fn random_id(prefix: &str) -> String {
    format!("{prefix}-{:08x}", rand::thread_rng().r#gen::<u32>())
}

impl Node {
    /// Имя человека для кабинетов: из genesis.json или из заявки на регистрацию.
    pub(super) fn person_name(&self, key: &str) -> String {
        if let Some(name) = self.config.staff_name(key) {
            return name.to_owned();
        }
        self.students()
            .get(key)
            .map_or_else(|| crate::short(key), |s| s.name.clone())
    }

    fn save_corrections(&self, requests: &[CorrectionRequest]) -> Result<(), ApiError> {
        self.storage.save_corrections(requests).map_err(internal)
    }
}

// ---------- исправление оценки ----------

#[derive(Deserialize)]
struct NewCorrection {
    student: String,
    subject: String,
    part: SemesterPart,
    new_points: u32,
    reason: String,
}

/// Преподаватель предлагает исправление и подписывает его своим ключом.
/// В цепочку оно попадёт, только когда офис регистратора поставит вторую подпись.
async fn propose_correction(
    State(node): State<Arc<Node>>,
    Extension(me): Me,
    Json(req): Json<NewCorrection>,
) -> ApiResult<Value> {
    me.require(&["teacher"])?;
    let teacher_key = me.public_key.clone();
    let Some(subject) = node.config.subject(&req.subject) else {
        return Err(bad_request("такого предмета нет"));
    };
    if !node.config.teaches(&teacher_key, &subject.id) {
        return Err(bad_request(format!("предмет «{}» ведёт другой преподаватель", subject.name)));
    }
    let reason = req.reason.trim().to_owned();
    if reason.is_empty() || reason.chars().count() > 200 {
        return Err(bad_request("укажите причину исправления (до 200 символов)"));
    }
    if req.new_points > req.part.max_points() {
        return Err(bad_request(format!(
            "за «{}» можно поставить от 0 до {} баллов",
            req.part.label(),
            req.part.max_points()
        )));
    }
    let state = node.pending_state();
    let Some(s) = state.student(&req.student) else {
        return Err(bad_request("студент не зарегистрирован"));
    };
    let Some(old) = s.grades.get(&(subject.id.clone(), req.part)).copied() else {
        return Err(bad_request(format!("оценка за «{}» ещё не поставлена", req.part.label())));
    };
    if old == req.new_points {
        return Err(bad_request("новая оценка совпадает со старой"));
    }
    let revision = s.corrections.get(&(subject.id.clone(), req.part)).copied().unwrap_or(0) + 1;

    let mut requests = node.correction_requests();
    let duplicate = requests
        .iter()
        .any(|r| r.student == req.student && r.subject == subject.id && r.part == req.part);
    if duplicate {
        return Err(bad_request("по этой оценке уже есть заявка, она ждёт офис регистратора"));
    }
    let message = correction_message(&req.student, &subject.id, req.part, old, req.new_points, revision, &reason, &teacher_key);
    let request = CorrectionRequest {
        id: random_id("c"),
        student: req.student.clone(),
        subject: subject.id.clone(),
        part: req.part,
        old_points: old,
        new_points: req.new_points,
        revision,
        reason,
        teacher: teacher_key,
        teacher_signature: me.key.sign(message.as_bytes()),
        created_at: unix_now(),
    };
    requests.push(request.clone());
    node.save_corrections(&requests)?;
    node.log(format!(
        "заявка на исправление: {} {} {} → {}",
        subject.name,
        req.part.as_str(),
        old,
        req.new_points
    ));
    Ok(Json(json!({ "id": request.id })))
}

/// Заявки, ждущие офиса регистратора, и история исправлений из цепочки.
async fn corrections(State(node): State<Arc<Node>>, Extension(me): Me) -> ApiResult<Value> {
    me.require(&["teacher", "dean"])?;
    let state = node.pending_state();
    let requests: Vec<Value> = node
        .correction_requests()
        .clone()
        .into_iter()
        .map(|r| {
            json!({
                "id": r.id,
                "student": r.student,
                "name": node.person_name(&r.student),
                "subject": node.config.subject_name(&r.subject),
                "part": r.part.label(),
                "old_points": r.old_points,
                "new_points": r.new_points,
                "reason": r.reason,
                "teacher": node.person_name(&r.teacher),
                "created_at": r.created_at,
            })
        })
        .collect();
    let history: Vec<Value> = state
        .corrections
        .iter()
        .rev()
        .map(|c| {
            json!({
                "name": node.person_name(&c.student),
                "subject": node.config.subject_name(&c.subject),
                "part": c.part.label(),
                "old_points": c.old_points,
                "new_points": c.new_points,
                "reason": c.reason,
                "teacher": node.person_name(&c.teacher),
                "dean": node.person_name(&c.dean),
                "block": c.at.map(|a| a.block),
                "time": c.at.map(|a| a.timestamp),
            })
        })
        .collect();
    Ok(Json(json!({ "can_approve": me.has("dean"), "requests": requests, "history": history })))
}

/// Офис регистратора ставит вторую подпись: транзакция с обеими подписями
/// уходит в сеть.
async fn approve_correction(State(node): State<Arc<Node>>, Extension(me): Me, Path(id): Path<String>) -> ApiResult<Value> {
    me.require(&["dean"])?;
    let Some(r) = node.correction_requests().iter().find(|r| r.id == id).cloned() else {
        return Err(bad_request("заявка не найдена"));
    };
    let tx_id = node.submit_as(&me, |_| TxPayload::GradeCorrection {
        student: r.student,
        subject: r.subject,
        part: r.part,
        old_points: r.old_points,
        new_points: r.new_points,
        revision: r.revision,
        reason: r.reason,
        teacher: r.teacher,
        teacher_signature: r.teacher_signature,
    })?;
    let mut requests = node.correction_requests();
    requests.retain(|x| x.id != id);
    node.save_corrections(&requests)?;
    Ok(Json(json!({ "tx_id": tx_id })))
}

async fn reject_correction(State(node): State<Arc<Node>>, Extension(me): Me, Path(id): Path<String>) -> ApiResult<Value> {
    me.require(&["dean"])?;
    let mut requests = node.correction_requests();
    let before = requests.len();
    requests.retain(|x| x.id != id);
    if requests.len() == before {
        return Err(bad_request("заявка не найдена"));
    }
    node.save_corrections(&requests)?;
    node.log(format!("заявка на исправление {id} отклонена"));
    Ok(Json(json!({ "ok": true })))
}

// ---------- задания и сдачи ----------

#[derive(Deserialize)]
struct NewAssignment {
    subject: String,
    title: String,
    deadline: u64,
}

async fn create_assignment(
    State(node): State<Arc<Node>>,
    Extension(me): Me,
    Json(req): Json<NewAssignment>,
) -> ApiResult<Value> {
    let id = random_id("a");
    let tx_id = node.submit_as(&me, |_| TxPayload::Assignment {
        id: id.clone(),
        subject: req.subject,
        title: req.title.trim().to_owned(),
        deadline: req.deadline,
    })?;
    Ok(Json(json!({ "id": id, "tx_id": tx_id })))
}

/// Задания (новые сверху) со всеми сдачами.
async fn assignments(State(node): State<Arc<Node>>, Extension(me): Me) -> ApiResult<Value> {
    me.require(&["teacher", "dean"])?;
    let state = node.pending_state();
    let mut list: Vec<_> = state.assignments.values().collect();
    list.sort_by_key(|a| std::cmp::Reverse(a.deadline));
    let list: Vec<Value> = list
        .into_iter()
        .map(|a| {
            let submissions: Vec<Value> = state
                .submissions
                .iter()
                .filter(|x| x.assignment == a.id)
                .map(|x| {
                    json!({
                        "student": x.student,
                        "name": node.person_name(&x.student),
                        "file_hash": x.file_hash,
                        "time": x.at.map(|l| l.timestamp),
                        "block": x.at.map(|l| l.block),
                        "on_time": x.on_time(a.deadline),
                    })
                })
                .collect();
            json!({
                "id": a.id,
                "subject": a.subject,
                "subject_name": node.config.subject_name(&a.subject),
                "title": a.title,
                "deadline": a.deadline,
                "pending": a.at.is_none(),
                "submissions": submissions,
            })
        })
        .collect();
    Ok(Json(json!(list)))
}

#[derive(Deserialize)]
struct CheckFile {
    assignment: String,
    file_hash: String,
}

/// Проверка присланного файла: браузер считает его SHA-256, узел ищет
/// такую сдачу в цепочке.
async fn check_file(State(node): State<Arc<Node>>, Extension(me): Me, Json(req): Json<CheckFile>) -> ApiResult<Value> {
    me.require(&["teacher", "dean"])?;
    if !is_hex_hash(&req.file_hash) {
        return Err(bad_request("неверный хеш файла"));
    }
    let state = node.pending_state();
    let Some(a) = state.assignments.get(&req.assignment) else {
        return Err(bad_request("задание не найдено"));
    };
    let matches: Vec<Value> = state
        .submissions
        .iter()
        .filter(|x| x.assignment == a.id && x.file_hash == req.file_hash)
        .map(|x| {
            json!({
                "name": node.person_name(&x.student),
                "time": x.at.map(|l| l.timestamp),
                "block": x.at.map(|l| l.block),
                "on_time": x.on_time(a.deadline),
            })
        })
        .collect();
    Ok(Json(json!({ "title": a.title, "deadline": a.deadline, "matches": matches })))
}

#[derive(Deserialize)]
struct SubmitRequest {
    student: String,
    assignment: String,
    file_hash: String,
    signature: String,
}

/// Сдача задания с телефона: хеш файла, подписанный студентом.
async fn submit(State(node): State<Arc<Node>>, Json(req): Json<SubmitRequest>) -> ApiResult<Value> {
    let tx = Transaction {
        payload: TxPayload::Submission {
            assignment: req.assignment,
            file_hash: req.file_hash,
        },
        signer: req.student,
        signature: req.signature,
    };
    let id = tx.id();
    if !node.submit_tx(tx)? {
        return Err(bad_request("этот файл уже отправлен"));
    }
    Ok(Json(json!({ "id": id })))
}

// ---------- перенос на новый телефон ----------

#[derive(Deserialize)]
struct MigrateRequest {
    old: String,
}

/// Переносит студента со старого ключа на новый (заявку с нового телефона).
/// Подписывает офис регистратора или преподаватель.
async fn migrate(
    State(node): State<Arc<Node>>,
    Extension(me): Me,
    Path(new): Path<String>,
    Json(req): Json<MigrateRequest>,
) -> ApiResult<Value> {
    if !is_valid_public_key(&new) || !node.students().contains_key(&new) {
        return Err(bad_request("заявки с новым ключом нет"));
    }
    let tx_id = node.submit_as(&me, |_| TxPayload::MigrateStudent {
        old: req.old.clone(),
        new: new.clone(),
    })?;
    // Профиль (ЕНТ, прошлые семестры) переходит к новой заявке.
    {
        let mut students = node.students();
        if let Some(old) = students.remove(&req.old)
            && let Some(info) = students.get_mut(&new)
            && info.profile.is_empty()
        {
            info.profile = old.profile;
        }
        node.storage.save_students(&students).map_err(internal)?;
    }
    node.log(format!("перенос студента на новый телефон: {}", crate::short(&new)));
    Ok(Json(json!({ "tx_id": tx_id })))
}
