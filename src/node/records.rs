//! Учебные данные: транскрипт студента, проверка транскрипта по ссылке
//! из QR, профиль (ЕНТ, группа, прошлые семестры) и экспорт в CSV.
//!
//! Транскрипт строится по подтверждённой цепочке (без очереди): у одной и той
//! же цепочки и одного профиля всегда один и тот же хеш.

use std::sync::Arc;

use axum::Router;
use axum::extract::{Extension, Json, Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use serde::Deserialize;
use serde_json::{Value, json};

use super::Node;
use super::api::{ApiError, ApiResult, bad_request, base_url, internal, qr_svg};
use super::cabinet::Me;
use crate::keys::verify_signature;
use crate::time::unix_now;
use crate::transaction::{SemesterPart, TxPayload, transcript_access_message};
use crate::transcript::{self, Profile, letter, parse_past_csv, past_to_csv, profile_hash};

/// На сколько секунд подпись запроса транскрипта может разойтись с часами узла.
const AUTH_WINDOW: u64 = 300;

pub fn routes() -> Router<Arc<Node>> {
    Router::new()
        .route("/api/student/{key}/transcript", get(student_transcript))
        .route("/api/verify", get(verify))
}

pub fn admin_routes() -> Router<Arc<Node>> {
    Router::new()
        .route("/api/admin/students/{key}/profile", get(get_profile).post(save_profile))
        .route("/api/admin/export/grades.csv", get(export_grades))
        .route("/api/admin/export/attendance.csv", get(export_attendance))
}

/// Транскрипт, ссылка для проверки и её QR.
fn transcript_view(node: &Node, key: &str, headers: &HeaderMap) -> Value {
    let state = node.lock().chain.state().clone();
    let info = node.students().get(key).cloned();
    let t = transcript::build(key, info.as_ref(), &state, &node.config);
    let url = format!("{}/verify?s={key}&h={}", base_url(node, headers), t.hash);
    json!({ "transcript": t, "verify_url": url, "qr_svg": qr_svg(&url) })
}

fn unauthorized(message: &str) -> ApiError {
    ApiError(StatusCode::UNAUTHORIZED, message.to_owned())
}

/// Проверяет, что запрос прислал владелец ключа. Ключи студентов видны
/// в обозревателе, поэтому телефон доказывает, что ключ его: заголовок
/// `x-unicoin-auth: <время>.<подпись строки transcript_access_message>`.
pub fn check_owner(headers: &HeaderMap, key: &str) -> Result<(), ApiError> {
    let auth = headers
        .get("x-unicoin-auth")
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| unauthorized("нужна подпись ключом студента"))?;
    let (ts, signature) = auth.split_once('.').ok_or_else(|| unauthorized("неверная подпись"))?;
    let ts: u64 = ts.parse().map_err(|_| unauthorized("неверная подпись"))?;
    if unix_now().abs_diff(ts) > AUTH_WINDOW {
        return Err(unauthorized("подпись устарела: проверьте время на телефоне"));
    }
    if !verify_signature(key, transcript_access_message(key, ts).as_bytes(), signature) {
        return Err(unauthorized("подпись недействительна"));
    }
    Ok(())
}

/// Транскрипт для самого студента.
async fn student_transcript(
    State(node): State<Arc<Node>>,
    Path(key): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Value> {
    check_owner(&headers, &key)?;
    if !node.lock().chain.state().is_registered(&key) {
        return Err(ApiError(StatusCode::NOT_FOUND, "студент ещё не зарегистрирован".into()));
    }
    Ok(Json(transcript_view(&node, &key, &headers)))
}

#[derive(Deserialize)]
struct VerifyQuery {
    s: String,
    h: String,
}

/// Проверка транскрипта по ссылке из QR. Данные показываются, только если
/// хеш в ссылке совпадает с транскриптом по цепочке прямо сейчас: ссылку
/// выдал студент, и подобрать её, зная лишь ключ, нельзя.
async fn verify(State(node): State<Arc<Node>>, Query(q): Query<VerifyQuery>) -> Json<Value> {
    let (state, height) = {
        let inner = node.lock();
        (inner.chain.state().clone(), inner.chain.tip().index)
    };
    let base = json!({ "node": node.name, "height": height, "checked_at": unix_now() });
    if !state.is_registered(&q.s) {
        return Json(json!({ "status": "unknown", "check": base }));
    }
    let info = node.students().get(&q.s).cloned();
    let t = transcript::build(&q.s, info.as_ref(), &state, &node.config);
    let valid = t.hash == q.h;
    Json(json!({
        "status": if valid { "valid" } else { "changed" },
        "check": base,
        "anchor": t.anchor,
        "transcript": valid.then_some(&t),
    }))
}

// ---------- профиль в кабинете ----------

async fn get_profile(
    State(node): State<Arc<Node>>,
    Extension(me): Me,
    Path(key): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Value> {
    me.require(&["teacher", "dean"])?;
    let Some(info) = node.students().get(&key).cloned() else {
        return Err(ApiError(
            StatusCode::NOT_FOUND,
            "профиль хранится у узла, где студент подавал заявку, а здесь заявки нет".into(),
        ));
    };
    let mut view = transcript_view(&node, &key, &headers);
    view["profile"] = json!({
        "name": info.name,
        "student_id": info.student_id,
        "group": info.profile.group,
        "ent": info.profile.ent,
        "past_csv": past_to_csv(&info.profile.past),
    });
    Ok(Json(view))
}

#[derive(Deserialize)]
struct SaveProfile {
    #[serde(default)]
    group: String,
    ent: Option<u32>,
    #[serde(default)]
    past_csv: String,
}

/// Сохраняет профиль вне цепочки и записывает его хеш в цепочку
/// (транзакция `ProfileAnchor`, подписанная этим кабинетом).
async fn save_profile(
    State(node): State<Arc<Node>>,
    Extension(me): Me,
    Path(key): Path<String>,
    Json(req): Json<SaveProfile>,
) -> ApiResult<Value> {
    me.require(&["teacher", "dean"])?;
    if !node.pending_state().is_registered(&key) {
        return Err(bad_request("студент ещё не зарегистрирован"));
    }
    let profile = Profile {
        group: req.group.trim().to_owned(),
        ent: req.ent,
        past: parse_past_csv(&req.past_csv).map_err(bad_request)?,
    };
    profile.validate().map_err(bad_request)?;

    let info = {
        let mut students = node.students();
        let Some(info) = students.get_mut(&key) else {
            return Err(bad_request("заявки с таким ключом нет"));
        };
        info.profile = profile;
        let info = info.clone();
        node.storage.save_students(&students).map_err(internal)?;
        info
    };

    let hash = profile_hash(&info);
    let current = node.pending_state().student(&key).and_then(|s| s.profile_anchor.clone());
    // Такой же хеш уже записан или ждёт в очереди — новая транзакция не нужна.
    let tx_id = if current.as_ref().is_some_and(|a| a.hash == hash) {
        None
    } else {
        Some(node.submit_as(&me, |_| TxPayload::ProfileAnchor {
            student: key,
            profile_hash: hash.clone(),
            version: current.map_or(1, |a| a.version + 1),
        })?)
    };
    node.log(format!("профиль студента {} сохранён", info.name));
    Ok(Json(json!({ "tx_id": tx_id, "profile_hash": hash })))
}

// ---------- экспорт ----------

/// CSV для Excel: UTF-8 с BOM, разделитель `;`.
fn csv_response(filename: &str, rows: Vec<Vec<String>>) -> Response {
    let mut out = String::from("\u{feff}");
    for row in rows {
        let fields: Vec<String> = row.iter().map(|f| csv_field(f)).collect();
        out.push_str(&fields.join(";"));
        out.push_str("\r\n");
    }
    (
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_owned()),
            (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{filename}\"")),
        ],
        out,
    )
        .into_response()
}

fn csv_field(field: &str) -> String {
    // Текст, начинающийся с = + - @, Excel принял бы за формулу.
    let field = if field.starts_with(['=', '+', '-', '@']) {
        format!("'{field}")
    } else {
        field.to_owned()
    };
    if field.contains([';', '"', '\n', '\r']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field
    }
}

/// Оценки по подтверждённой цепочке: студент × предмет.
async fn export_grades(State(node): State<Arc<Node>>, Extension(me): Me) -> Result<Response, ApiError> {
    me.require(&["teacher", "dean"])?;
    let state = node.lock().chain.state().clone();
    let students = node.students().clone();
    let mut rows = vec![
        ["Студент", "Студенческий", "Группа", "Ключ", "Предмет", "Атт 1", "Атт 2", "Финал", "Итого", "Буква"]
            .map(String::from)
            .to_vec(),
    ];
    let mut keys: Vec<&String> = state.students.keys().collect();
    keys.sort_by_key(|k| students.get(*k).map(|i| i.name.clone()).unwrap_or_default());
    for key in keys {
        let s = &state.students[key];
        let info = students.get(key).cloned().unwrap_or_default();
        for subject in &node.config.genesis.subjects {
            let get = |p| s.grades.get(&(subject.id.clone(), p)).copied();
            let parts = SemesterPart::ALL.map(get);
            if parts.iter().all(Option::is_none) {
                continue;
            }
            let total: u32 = parts.iter().flatten().sum();
            let complete = parts.iter().all(Option::is_some);
            let cell = |v: Option<u32>| v.map(|v| v.to_string()).unwrap_or_default();
            rows.push(vec![
                info.name.clone(),
                info.student_id.clone(),
                info.profile.group.clone(),
                key.clone(),
                subject.name.clone(),
                cell(parts[0]),
                cell(parts[1]),
                cell(parts[2]),
                total.to_string(),
                if complete { letter(total).0.to_owned() } else { String::new() },
            ]);
        }
    }
    Ok(csv_response("grades.csv", rows))
}

/// Посещаемость по подтверждённой цепочке: одна строка — одна отметка.
async fn export_attendance(State(node): State<Arc<Node>>, Extension(me): Me) -> Result<Response, ApiError> {
    me.require(&["teacher", "dean"])?;
    let state = node.lock().chain.state().clone();
    let students = node.students().clone();
    let mut lines: Vec<Vec<String>> = Vec::new();
    for (key, s) in &state.students {
        let info = students.get(key).cloned().unwrap_or_default();
        for v in &s.visits {
            lines.push(vec![
                v.date.clone(),
                node.config.subject_name(&v.subject).to_owned(),
                v.lesson_id.clone(),
                info.name.clone(),
                info.student_id.clone(),
                key.clone(),
                if v.manual { "вручную" } else { "подпись студента" }.to_owned(),
            ]);
        }
    }
    lines.sort();
    let mut rows = vec![
        ["Дата", "Предмет", "Пара", "Студент", "Студенческий", "Ключ", "Отметка"]
            .map(String::from)
            .to_vec(),
    ];
    rows.extend(lines);
    Ok(csv_response("attendance.csv", rows))
}
