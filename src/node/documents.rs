//! Документы, выданные контрактами, и их проверка по QR.
//!
//! Номер документа виден в блокчейне всем, поэтому одного номера мало: имя
//! и содержимое открываются только по ссылке владельца. В ней есть код,
//! который узел получает из своего секрета, — подобрать его нельзя.
//!
//! Все документы — учебные образцы: это написано и в ответе API, и на странице.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::Router;
use axum::extract::{Json, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::get;
use serde::Deserialize;
use serde_json::{Value, json};

use super::Node;
use super::api::{ApiError, ApiResult, base_url, qr_svg};
use super::cabinet::role_name;
use super::records::check_owner;
use crate::contract::Document;
use crate::state::State as ChainState;
use crate::time::unix_now;
use crate::transaction::text_hash;
use crate::transcript::{self, CURRENT_SEMESTER, Transcript};
use crate::validation::validate_chain;

pub fn routes() -> Router<Arc<Node>> {
    Router::new()
        .route("/api/documents/{number}/link", get(link))
        .route("/api/verify/document", get(verify_document))
        .route("/api/verify/case", get(verify_case))
}

impl Node {
    /// Код доступа к документу: без секрета узла его не получить.
    fn document_code(&self, number: &str) -> String {
        text_hash(&format!("unicoin-document|{}|{number}", self.secret))[..32].to_owned()
    }

    fn document_url(&self, number: &str, headers: &HeaderMap) -> String {
        format!("{}/verify?d={number}&k={}", base_url(self, headers), self.document_code(number))
    }
}

/// Документы студента, новые сверху.
pub fn list(state: &ChainState, student: &str) -> Vec<Value> {
    state
        .documents
        .values()
        .rev()
        .filter(|d| d.student == student)
        .map(summary)
        .collect()
}

fn summary(d: &Document) -> Value {
    json!({
        "number": d.number,
        "kind": d.kind,
        "title": d.title,
        "fields": d.fields,
        "case": d.case,
        "valid_until": d.valid_until,
        "time": d.at.map(|a| a.timestamp),
        "block": d.at.map(|a| a.block),
    })
}

fn not_found() -> ApiError {
    ApiError(StatusCode::NOT_FOUND, "такого документа в блокчейне нет".into())
}

#[derive(Deserialize)]
struct LinkQuery {
    student: String,
}

/// Ссылка и QR документа — только владельцу: телефон подписывает запрос.
async fn link(
    State(node): State<Arc<Node>>,
    Path(number): Path<String>,
    Query(q): Query<LinkQuery>,
    headers: HeaderMap,
) -> ApiResult<Value> {
    check_owner(&headers, &q.student)?;
    let state = node.lock().chain.state().clone();
    let d = state.documents.get(&number).ok_or_else(not_found)?;
    if d.student != q.student {
        return Err(ApiError(StatusCode::FORBIDDEN, "это документ другого студента".into()));
    }
    let url = node.document_url(&number, &headers);
    Ok(Json(json!({ "url": url, "qr_svg": qr_svg(&url) })))
}

#[derive(Deserialize)]
struct DocumentQuery {
    d: String,
    #[serde(default)]
    k: String,
}

/// Проверка документа. Без кода доступа видно только то, что и так есть
/// в блокчейне: такой документ выдавали, и действует ли он.
async fn verify_document(
    State(node): State<Arc<Node>>,
    Query(q): Query<DocumentQuery>,
    headers: HeaderMap,
) -> ApiResult<Value> {
    let (state, blocks) = {
        let inner = node.lock();
        (inner.chain.state().clone(), inner.chain.blocks().to_vec())
    };
    let d = state.documents.get(&q.d).ok_or_else(not_found)?;
    let full = q.k == node.document_code(&d.number);
    let now = unix_now();
    let mut view = json!({
        "status": if d.valid_until.is_some_and(|t| t < now) { "expired" } else { "valid" },
        "document": summary(d),
        "full": full,
        "signed_by": signatures(&state, &d.case),
        "check": { "node": node.name, "height": blocks.len() - 1, "checked_at": now },
        "sample": "УЧЕБНЫЙ ОБРАЗЕЦ: не является официальным документом",
    });
    if full {
        let info = node.students().get(&d.student).cloned();
        let name = info.as_ref().map(|i| i.name.clone());
        view["person"] = json!({
            "name": name,
            "student_id": info.as_ref().map(|i| &i.student_id),
            "group": info.as_ref().map(|i| &i.profile.group),
        });
        if d.kind == "transcript" {
            // Оценки на момент выдачи: состояние строится до блока с документом.
            let until = d.at.map_or(blocks.len(), |a| a.block as usize + 1);
            let then = validate_chain(&blocks[..until], &node.config, now).unwrap_or_else(|_| state.clone());
            let t = transcript::build(&d.student, info.as_ref(), &then, &node.config);
            view["transcript"] = json!(for_period(t, &d.fields, &node.config.genesis.semester_start));
        }
        let url = node.document_url(&d.number, &headers);
        view["qr_svg"] = json!(qr_svg(&url));
    }
    Ok(Json(view))
}

/// Оставляет в транскрипте заказанный период: год («2025») или семестр
/// («2025 осень») ищется в названии семестра. Год текущего семестра берётся
/// из даты его начала.
fn for_period(mut t: Transcript, fields: &BTreeMap<String, String>, semester_start: &str) -> Transcript {
    if fields.get("Вид").is_none_or(|v| v == "all") {
        return t;
    }
    let period = fields.get("Период").map(|p| p.trim().to_lowercase()).unwrap_or_default();
    t.keep_semesters(|name| {
        name.to_lowercase().contains(&period)
            || (name == CURRENT_SEMESTER && !period.is_empty() && semester_start.starts_with(&period))
    });
    t
}

/// Кто подписал дело: роли с отметкой «готово».
fn signatures(state: &ChainState, case: &str) -> Vec<String> {
    state
        .cases
        .get(case)
        .and_then(|c| c.data["steps"].as_array())
        .into_iter()
        .flatten()
        .filter(|s| s["state"] == "done")
        .filter_map(|s| s["role"].as_str())
        .map(|r| role_name(r).to_owned())
        .collect()
}

#[derive(Deserialize)]
struct CaseQuery {
    c: String,
}

/// Проверка меморандума или приказа: стороны, срок и отпечаток файла.
/// Здесь нет персональных данных, поэтому код доступа не нужен.
async fn verify_case(
    State(node): State<Arc<Node>>,
    Query(q): Query<CaseQuery>,
    headers: HeaderMap,
) -> ApiResult<Value> {
    let (state, height) = {
        let inner = node.lock();
        (inner.chain.pending_state(&inner.mempool), inner.chain.tip().index)
    };
    let c = state
        .cases
        .get(&q.c)
        .filter(|c| c.contract == "memorandum")
        .ok_or_else(not_found)?;
    let url = format!("{}/verify?c={}", base_url(&node, &headers), c.id);
    Ok(Json(json!({
        "case": c.id,
        "kind": c.data["kind"],
        "title": c.data["title"],
        "partner": c.data["partner"],
        "partner_person": c.data["partner_person"],
        "file_hash": c.data["file_hash"],
        "valid_to": c.data["valid_to"],
        "active": c.data["active"] == true,
        "status": c.status,
        "signed_by": signatures(&state, &c.id),
        "pending": c.at.is_none(),
        "time": c.at.map(|a| a.timestamp),
        "block": c.at.map(|a| a.block),
        "url": url,
        "qr_svg": qr_svg(&url),
        "check": { "node": node.name, "height": height, "checked_at": unix_now() },
    })))
}
