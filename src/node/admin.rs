//! API панели преподавателя. Закрыто паролем из `node.toml` (HTTP Basic:
//! имя любое, пароль — `admin_password`). Транзакции подписываются ключом
//! преподавателя, который лежит на этом узле.

use std::sync::Arc;

use axum::Router;
use axum::extract::{Json, Path, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::Deserialize;
use serde_json::{Value, json};

use super::Node;
use super::api::{ApiError, ApiResult, bad_request, base_url, order_views, qr_svg, registration_status};
use crate::lesson::Lesson;
use crate::time::unix_now;
use crate::transaction::{Mark, SemesterPart, Transaction, TxPayload, order_code};

pub fn routes() -> Router<Arc<Node>> {
    Router::new()
        .route("/admin", get(super::web::admin_page))
        .route("/api/admin/students", get(students))
        .route("/api/admin/students/{key}/approve", post(approve))
        .route("/api/admin/register-link", get(register_link))
        .route("/api/admin/lessons", get(lessons).post(start_lesson))
        .route("/api/admin/lessons/{id}", get(lesson))
        .route("/api/admin/lessons/{id}/add", post(add_to_lesson))
        .route("/api/admin/lessons/{id}/remove", post(remove_from_lesson))
        .route("/api/admin/lessons/{id}/close", post(close_lesson))
        .route("/api/admin/grades", get(grades).post(set_grade))
        .route("/api/admin/orders", get(orders))
        .route("/api/admin/orders/{id}/issued", post(mark_issued))
}

/// Пропускает только запросы с паролем панели.
pub async fn auth(State(node): State<Arc<Node>>, req: Request, next: Next) -> Response {
    let (Some(_), Some(password)) = (&node.teacher, &node.admin_password) else {
        return (
            StatusCode::NOT_FOUND,
            "На этом узле панель преподавателя не включена: в node.toml нет teacher_key.",
        )
            .into_response();
    };
    let ok = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Basic "))
        .and_then(|b| BASE64.decode(b.trim()).ok())
        .and_then(|b| String::from_utf8(b).ok())
        .is_some_and(|s| s.split_once(':').is_some_and(|(_, p)| p == password));
    if ok {
        next.run(req).await
    } else {
        (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, "Basic realm=\"UniCoin\", charset=\"UTF-8\"")],
            "Нужен пароль панели преподавателя (admin_password в node.toml).",
        )
            .into_response()
    }
}

impl Node {
    pub(super) fn teacher_key(&self) -> &crate::keys::KeyPair {
        self.teacher.as_ref().expect("маршруты панели закрыты без ключа преподавателя")
    }

    /// Подписывает транзакцию ключом преподавателя и отправляет в сеть.
    pub(super) fn submit_as_teacher(&self, payload: TxPayload) -> Result<String, ApiError> {
        let tx = Transaction::signed(payload, self.teacher_key());
        let id = tx.id();
        let kind = tx.kind();
        if !self.submit_tx(tx)? {
            return Err(bad_request("такая транзакция уже ждёт в очереди"));
        }
        self.log(format!("преподаватель отправил {kind} {}", &id[..8]));
        Ok(id)
    }

    fn student_name(&self, key: &str) -> Option<String> {
        self.students().get(key).map(|s| s.name.clone())
    }
}

// ---------- студенты ----------

/// Заявки и зарегистрированные студенты. Студенты, которых зарегистрировали
/// через другой узел, показываются без имени.
async fn students(State(node): State<Arc<Node>>) -> Json<Value> {
    let (chain_state, pending) = {
        let inner = node.lock();
        (inner.chain.state().clone(), inner.chain.pending_state(&inner.mempool))
    };
    let requests = node.students().clone();
    let mut keys: Vec<&String> = requests.keys().chain(pending.students.keys()).collect();
    keys.sort();
    keys.dedup();
    // Новая заявка с номером студенческого, который уже зарегистрирован, —
    // скорее всего, студент сменил телефон: предлагаем перенос.
    let migrate_from = |key: &str, student_id: &str| -> Option<(String, String)> {
        let id = student_id.trim().to_lowercase();
        requests
            .iter()
            .filter(|(k, i)| k.as_str() != key && i.student_id.trim().to_lowercase() == id)
            .find(|(k, _)| pending.is_registered(k))
            .map(|(k, i)| (k.clone(), i.name.clone()))
    };
    let mut list: Vec<Value> = keys
        .into_iter()
        .map(|key| {
            let info = requests.get(key);
            let status = registration_status(&node, &chain_state, &pending, key);
            let from = info
                .filter(|_| status == "requested")
                .and_then(|i| migrate_from(key, &i.student_id));
            json!({
                "key": key,
                "name": info.map(|i| i.name.clone()),
                "student_id": info.map(|i| i.student_id.clone()),
                "requested_at": info.map(|i| i.requested_at),
                "status": status,
                "balance": chain_state.student(key).map_or(0, |s| s.balance),
                "migrate_from": from.map(|(k, name)| json!({ "key": k, "name": name })),
            })
        })
        .collect();
    // Сначала заявки, ждущие подтверждения, потом остальные по имени.
    list.sort_by_key(|s| (s["status"] != "requested", s["name"].as_str().unwrap_or("").to_owned()));
    Json(json!(list))
}

async fn approve(State(node): State<Arc<Node>>, Path(key): Path<String>) -> ApiResult<Value> {
    let Some(name) = node.student_name(&key) else {
        return Err(bad_request("заявки с таким ключом нет"));
    };
    let tx_id = node.submit_as_teacher(TxPayload::RegisterStudent { student: key })?;
    node.log(format!("регистрация подтверждена: {name}"));
    Ok(Json(json!({ "tx_id": tx_id })))
}

/// Ссылка на страницу регистрации и её QR.
async fn register_link(State(node): State<Arc<Node>>, headers: HeaderMap) -> Json<Value> {
    let url = format!("{}/", base_url(&node, &headers));
    Json(json!({ "url": url, "qr_svg": qr_svg(&url) }))
}

// ---------- пары ----------

#[derive(Deserialize)]
struct StartLesson {
    subject: String,
    /// Зона пары: координаты ноутбука и радиус. Нет — без проверки геопозиции.
    #[serde(default)]
    geofence: Option<crate::lesson::Geofence>,
}

async fn start_lesson(State(node): State<Arc<Node>>, Json(req): Json<StartLesson>) -> ApiResult<Value> {
    let Some(subject) = node.config.subject(&req.subject) else {
        return Err(bad_request("такого предмета нет в genesis.json"));
    };
    if !node.config.teaches(&node.teacher_key().public_key(), &subject.id) {
        return Err(bad_request(format!("предмет «{}» ведёт другой преподаватель", subject.name)));
    }
    let mut lesson = Lesson::new(&subject.id, unix_now());
    if let Some(zone) = req.geofence {
        if !(10.0..=5000.0).contains(&zone.radius) {
            return Err(bad_request("радиус зоны — от 10 до 5000 м"));
        }
        lesson.geofence = Some(zone);
    }
    let id = lesson.id.clone();
    node.log(format!(
        "начата пара {id}: {}{}",
        subject.name,
        lesson.geofence.map_or(String::new(), |z| format!(", геозона {} м", z.radius))
    ));
    node.lessons().open.insert(id.clone(), lesson);
    Ok(Json(json!({ "id": id })))
}

async fn lessons(State(node): State<Arc<Node>>) -> Json<Value> {
    let lessons = node.lessons();
    let list: Vec<Value> = lessons
        .open
        .values()
        .map(|l| {
            json!({
                "id": l.id,
                "subject": l.subject,
                "subject_name": node.config.subject_name(&l.subject),
                "opened_at": l.opened_at,
                "count": l.checkins.len(),
            })
        })
        .collect();
    Json(json!(list))
}

/// Текущий QR-код (SVG) и список отметившихся. Панель опрашивает его раз в секунду.
async fn lesson(State(node): State<Arc<Node>>, Path(id): Path<String>, headers: HeaderMap) -> ApiResult<Value> {
    let (subject, date, code, left, checkins, geofence) = {
        let mut lessons = node.lessons();
        let lesson = lessons.get_mut(&id)?;
        let (code, left) = lesson.current_code(unix_now());
        (lesson.subject.clone(), lesson.date.clone(), code, left, lesson.checkins.clone(), lesson.geofence)
    };
    // geo=1 — телефон сразу спросит геопозицию, а не после первой ошибки.
    let geo = if geofence.is_some() { "&geo=1" } else { "" };
    let url = format!("{}/checkin?lesson={id}&code={code}{geo}", base_url(&node, &headers));
    let checkins: Vec<Value> = checkins
        .iter()
        .map(|c| {
            json!({
                "student": c.student,
                "name": node.student_name(&c.student),
                "manual": c.mark == Mark::Manual,
                "at": c.at,
                "distance": c.distance.map(|d| d.round()),
            })
        })
        .collect();
    Ok(Json(json!({
        "id": id,
        "subject": subject,
        "subject_name": node.config.subject_name(&subject),
        "date": date,
        "code": code,
        "seconds_left": left,
        "url": url,
        "qr_svg": qr_svg(&url),
        "checkins": checkins,
        "geofence": geofence,
    })))
}

#[derive(Deserialize)]
struct StudentRef {
    student: String,
}

/// Ручная отметка: помечается как «без подписи студента».
async fn add_to_lesson(
    State(node): State<Arc<Node>>,
    Path(id): Path<String>,
    Json(req): Json<StudentRef>,
) -> ApiResult<Value> {
    let registered = {
        let inner = node.lock();
        inner.chain.pending_state(&inner.mempool).is_registered(&req.student)
    };
    if !registered {
        return Err(bad_request("студент не зарегистрирован"));
    }
    node.lessons().get_mut(&id)?.add_manual(&req.student, unix_now())?;
    Ok(Json(json!({ "ok": true })))
}

async fn remove_from_lesson(
    State(node): State<Arc<Node>>,
    Path(id): Path<String>,
    Json(req): Json<StudentRef>,
) -> ApiResult<Value> {
    node.lessons().get_mut(&id)?.remove(&req.student)?;
    Ok(Json(json!({ "ok": true })))
}

/// Закрывает пару: собирает `Attendance` со всеми отметками (с подписями
/// студентов), подписывает ключом преподавателя и отправляет в сеть.
/// Пустая пара просто закрывается без транзакции.
async fn close_lesson(State(node): State<Arc<Node>>, Path(id): Path<String>) -> ApiResult<Value> {
    let lesson = node.lessons().get_mut(&id)?.clone();
    let count = lesson.checkins.len();
    let tx_id = if count == 0 {
        None
    } else {
        Some(node.submit_as_teacher(lesson.to_payload())?)
    };
    node.lessons().open.remove(&id);
    node.log(format!("пара {id} закрыта, отметок: {count}"));
    Ok(Json(json!({ "tx_id": tx_id, "count": count })))
}

// ---------- оценки ----------

/// Таблица «студенты × Атт 1 / Атт 2 / Финал» по всем предметам.
async fn grades(State(node): State<Arc<Node>>) -> Json<Value> {
    let (chain_state, pending) = {
        let inner = node.lock();
        (inner.chain.state().clone(), inner.chain.pending_state(&inner.mempool))
    };
    let students: Vec<Value> = pending
        .students
        .iter()
        .map(|(key, s)| {
            let grades: Vec<Value> = s
                .grades
                .iter()
                .map(|((subject, part), points)| {
                    let in_chain = chain_state
                        .student(key)
                        .is_some_and(|c| c.grades.contains_key(&(subject.clone(), *part)));
                    json!({ "subject": subject, "part": part, "points": points, "pending": !in_chain })
                })
                .collect();
            json!({ "key": key, "name": node.student_name(key), "grades": grades })
        })
        .collect();
    Json(json!({ "students": students }))
}

#[derive(Deserialize)]
struct SetGrade {
    student: String,
    subject: String,
    part: SemesterPart,
    points: u32,
}

async fn set_grade(State(node): State<Arc<Node>>, Json(req): Json<SetGrade>) -> ApiResult<Value> {
    let tx_id = node.submit_as_teacher(TxPayload::Grade {
        student: req.student,
        subject: req.subject,
        part: req.part,
        points: req.points,
    })?;
    Ok(Json(json!({ "tx_id": tx_id })))
}

// ---------- заказы ----------

async fn orders(State(node): State<Arc<Node>>) -> Json<Value> {
    let pending = {
        let inner = node.lock();
        inner.chain.pending_state(&inner.mempool)
    };
    let list: Vec<Value> = order_views(&node, &pending, None)
        .into_iter()
        .map(|o| {
            let name = node.student_name(&o.student);
            let mut v = json!(o);
            v["name"] = json!(name);
            v
        })
        .collect();
    Json(json!(list))
}

/// Отметка «Выдано». Хранится вне блокчейна, в `issued.json`.
async fn mark_issued(State(node): State<Arc<Node>>, Path(id): Path<String>) -> ApiResult<Value> {
    let paid = node.lock().chain.state().orders.iter().any(|o| o.id == id);
    if !paid {
        return Err(bad_request("заказ ещё не попал в блок или не существует"));
    }
    let mut issued = node.issued();
    issued.insert(id.clone());
    node.storage
        .save_issued(&issued)
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")))?;
    node.log(format!("заказ {} выдан", order_code(&id)));
    Ok(Json(json!({ "ok": true })))
}
