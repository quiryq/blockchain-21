//! API кабинетов для учёбы: студенты и заявки, пары, оценки, заказы.
//! Вход и ключи — в модуле `cabinet`, каждое действие подписывает ключ
//! открытого кабинета.

use std::sync::Arc;

use axum::Router;
use axum::extract::{Extension, Json, Path, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use serde::Deserialize;
use serde_json::{Value, json};

use super::Node;
use super::api::{ApiError, ApiResult, bad_request, base_url, internal, order_views, qr_svg, registration_status};
use super::cabinet::{Cabinet, Me};
use crate::lesson::Lesson;
use crate::storage::PersonKind;
use crate::time::unix_now;
use crate::transaction::{Mark, SemesterPart, TxPayload, order_code};

pub fn routes() -> Router<Arc<Node>> {
    Router::new()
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

impl Node {
    fn student_name(&self, key: &str) -> Option<String> {
        self.students().get(key).map(|s| s.name.clone())
    }
}

// ---------- студенты ----------

/// Заявки и зарегистрированные студенты. Студенты, которых зарегистрировали
/// через другой узел, показываются без имени.
async fn students(State(node): State<Arc<Node>>, Extension(me): Me) -> ApiResult<Value> {
    me.require(&["teacher", "dean"])?;
    let (chain_state, pending) = node.states();
    let mut requests = node.students().clone();
    requests.retain(|_, i| i.kind == PersonKind::Student);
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
                "balance": chain_state.balance(key),
                "migrate_from": from.map(|(k, name)| json!({ "key": k, "name": name })),
            })
        })
        .collect();
    // Сначала заявки, ждущие подтверждения, потом остальные по имени.
    list.sort_by_key(|s| (s["status"] != "requested", s["name"].as_str().unwrap_or("").to_owned()));
    Ok(Json(json!(list)))
}

async fn approve(State(node): State<Arc<Node>>, Extension(me): Me, Path(key): Path<String>) -> ApiResult<Value> {
    let info = node.students().get(&key).cloned();
    let Some(name) = info.filter(|i| i.kind == PersonKind::Student).map(|i| i.name) else {
        return Err(bad_request("заявки студента с таким ключом нет"));
    };
    let tx_id = node.submit_as(&me, |_| TxPayload::RegisterStudent { student: key })?;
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

async fn start_lesson(
    State(node): State<Arc<Node>>,
    Extension(me): Me,
    Json(req): Json<StartLesson>,
) -> ApiResult<Value> {
    me.require(&["teacher"])?;
    let Some(subject) = node.config.subject(&req.subject) else {
        return Err(bad_request("такого предмета нет в genesis.json"));
    };
    if !node.config.teaches(&me.public_key, &subject.id) {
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

/// Пару ведёт преподаватель её предмета: другие кабинеты её не трогают.
fn my_lesson(node: &Node, me: &Cabinet, id: &str) -> Result<(), ApiError> {
    let subject = node.lessons().get_mut(id)?.subject.clone();
    if node.config.teaches(&me.public_key, &subject) {
        Ok(())
    } else {
        Err(bad_request("эту пару ведёт другой преподаватель"))
    }
}

async fn lessons(State(node): State<Arc<Node>>, Extension(me): Me) -> Json<Value> {
    let lessons = node.lessons();
    let list: Vec<Value> = lessons
        .open
        .values()
        .filter(|l| node.config.teaches(&me.public_key, &l.subject))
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
async fn lesson(
    State(node): State<Arc<Node>>,
    Extension(me): Me,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Value> {
    my_lesson(&node, &me, &id)?;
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
    Extension(me): Me,
    Path(id): Path<String>,
    Json(req): Json<StudentRef>,
) -> ApiResult<Value> {
    my_lesson(&node, &me, &id)?;
    if !node.pending_state().is_registered(&req.student) {
        return Err(bad_request("студент не зарегистрирован"));
    }
    node.lessons().get_mut(&id)?.add_manual(&req.student, unix_now())?;
    Ok(Json(json!({ "ok": true })))
}

async fn remove_from_lesson(
    State(node): State<Arc<Node>>,
    Extension(me): Me,
    Path(id): Path<String>,
    Json(req): Json<StudentRef>,
) -> ApiResult<Value> {
    my_lesson(&node, &me, &id)?;
    node.lessons().get_mut(&id)?.remove(&req.student)?;
    Ok(Json(json!({ "ok": true })))
}

/// Закрывает пару: собирает `Attendance` со всеми отметками (с подписями
/// студентов), подписывает ключом преподавателя и отправляет в сеть.
/// Пустая пара просто закрывается без транзакции.
async fn close_lesson(State(node): State<Arc<Node>>, Extension(me): Me, Path(id): Path<String>) -> ApiResult<Value> {
    my_lesson(&node, &me, &id)?;
    let lesson = node.lessons().get_mut(&id)?.clone();
    let count = lesson.checkins.len();
    let tx_id = if count == 0 {
        None
    } else {
        Some(node.submit_as(&me, |_| lesson.to_payload())?)
    };
    node.lessons().open.remove(&id);
    node.log(format!("пара {id} закрыта, отметок: {count}"));
    Ok(Json(json!({ "tx_id": tx_id, "count": count })))
}

// ---------- оценки ----------

/// Таблица «студенты × Атт 1 / Атт 2 / Финал» по всем предметам.
async fn grades(State(node): State<Arc<Node>>, Extension(me): Me) -> ApiResult<Value> {
    me.require(&["teacher", "dean"])?;
    let (chain_state, pending) = node.states();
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
    Ok(Json(json!({ "students": students })))
}

#[derive(Deserialize)]
struct SetGrade {
    student: String,
    subject: String,
    part: SemesterPart,
    points: u32,
}

async fn set_grade(State(node): State<Arc<Node>>, Extension(me): Me, Json(req): Json<SetGrade>) -> ApiResult<Value> {
    let tx_id = node.submit_as(&me, |_| TxPayload::Grade {
        student: req.student,
        subject: req.subject,
        part: req.part,
        points: req.points,
    })?;
    Ok(Json(json!({ "tx_id": tx_id })))
}

// ---------- заказы ----------

async fn orders(State(node): State<Arc<Node>>, Extension(me): Me) -> ApiResult<Value> {
    me.require(&["merchant"])?;
    let pending = node.pending_state();
    let list: Vec<Value> = order_views(&node, &pending, None)
        .into_iter()
        .map(|o| {
            let name = node.student_name(&o.student);
            let mut v = json!(o);
            v["name"] = json!(name);
            v
        })
        .collect();
    Ok(Json(json!(list)))
}

/// Отметка «Выдано». Хранится вне блокчейна, в `issued.json`.
async fn mark_issued(State(node): State<Arc<Node>>, Extension(me): Me, Path(id): Path<String>) -> ApiResult<Value> {
    me.require(&["merchant"])?;
    let paid = node.lock().chain.state().orders.iter().any(|o| o.id == id);
    if !paid {
        return Err(bad_request("заказ ещё не попал в блок или не существует"));
    }
    let mut issued = node.issued();
    issued.insert(id.clone());
    node.storage.save_issued(&issued).map_err(internal)?;
    node.log(format!("заказ {} выдан", order_code(&id)));
    Ok(Json(json!({ "ok": true })))
}
