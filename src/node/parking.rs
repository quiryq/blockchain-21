//! Парковка за монеты: оплата с телефона, талоны и проверка по госномеру.
//!
//! Оплата — транзакция `Parking`, подписанная студентом. Госномер в цепочку
//! не попадает: узел, принявший оплату, хранит его в `parking.json`
//! по id транзакции. Время парковки отсчитывается с момента оплаты;
//! если у этой машины ещё идёт оплаченное время, новое добавляется в конец.

use std::collections::HashMap;
use std::sync::Arc;

use axum::Router;
use axum::extract::{Json, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::Node;
use super::api::{ApiError, ApiResult, bad_request};
use crate::state::State as ChainState;
use crate::storage::ParkingTicket;
use crate::time::unix_now;
use crate::transaction::{Transaction, TxPayload};

pub fn routes() -> Router<Arc<Node>> {
    Router::new().route("/api/parking", post(pay))
}

pub fn admin_routes() -> Router<Arc<Node>> {
    Router::new().route("/api/admin/parking", get(list))
}

/// Госномер в одном виде: заглавные латинские буквы и цифры. Кириллица,
/// похожая на латиницу (А, В, Е, К, М, Н, О, Р, С, Т, У, Х), заменяется:
/// на телефоне с русской раскладкой номер часто набирают ею.
pub fn normalize_plate(raw: &str) -> Option<String> {
    let mut plate = String::new();
    for c in raw.chars().flat_map(char::to_uppercase) {
        let c = match c {
            ' ' | '-' => continue,
            'А' => 'A',
            'В' => 'B',
            'Е' => 'E',
            'К' => 'K',
            'М' => 'M',
            'Н' => 'H',
            'О' => 'O',
            'Р' => 'P',
            'С' => 'C',
            'Т' => 'T',
            'У' => 'Y',
            'Х' => 'X',
            c if c.is_ascii_uppercase() || c.is_ascii_digit() => c,
            _ => return None,
        };
        plate.push(c);
    }
    (4..=10).contains(&plate.len()).then_some(plate)
}

#[derive(Debug, Clone, Serialize)]
pub struct Session {
    pub id: String,
    pub student: String,
    /// `None` — оплату принял другой узел, госномер известен только ему.
    pub plate: Option<String>,
    pub hours: u32,
    pub price: u64,
    pub start: u64,
    pub end: u64,
    /// `pending` — ждёт блока, `upcoming` — начнётся после текущей оплаты
    /// этой же машины, `active` — идёт, `expired` — закончилась.
    pub status: &'static str,
}

/// Все парковки по состоянию (с учётом очереди), новые сверху.
pub fn sessions(node: &Node, state: &ChainState, now: u64) -> Vec<Session> {
    let tickets = node.parking_tickets();
    let mut busy_until: HashMap<String, u64> = HashMap::new();
    let mut list: Vec<Session> = state
        .parkings
        .iter()
        .map(|p| {
            let ticket = tickets.get(&p.id);
            let paid_at = ticket.map(|t| t.paid_at).or(p.at.map(|a| a.timestamp)).unwrap_or(now);
            let plate = ticket.map(|t| t.plate.clone());
            let start = match &plate {
                Some(plate) => paid_at.max(busy_until.get(plate).copied().unwrap_or(0)),
                None => paid_at,
            };
            let end = start + u64::from(p.hours) * 3600;
            if let Some(plate) = &plate {
                busy_until.insert(plate.clone(), end);
            }
            let status = if p.at.is_none() {
                "pending"
            } else if now >= end {
                "expired"
            } else if now < start {
                "upcoming"
            } else {
                "active"
            };
            Session {
                id: p.id.clone(),
                student: p.student.clone(),
                plate,
                hours: p.hours,
                price: p.price,
                start,
                end,
                status,
            }
        })
        .collect();
    list.reverse();
    list
}

#[derive(Deserialize)]
struct PayRequest {
    student: String,
    plate: String,
    hours: u32,
    price: u64,
    nonce: u64,
    signature: String,
}

/// Оплата парковки с телефона: подписанная студентом транзакция + госномер.
async fn pay(State(node): State<Arc<Node>>, Json(req): Json<PayRequest>) -> ApiResult<Value> {
    let Some(plate) = normalize_plate(&req.plate) else {
        return Err(bad_request("госномер: 4–10 латинских букв и цифр, например 123ABC02"));
    };
    let tx = Transaction {
        payload: TxPayload::Parking {
            hours: req.hours,
            price: req.price,
            nonce: req.nonce,
        },
        signer: req.student.clone(),
        signature: req.signature,
    };
    let id = tx.id();
    if !node.submit_tx(tx)? {
        return Err(bad_request("эта оплата уже отправлена"));
    }
    let now = unix_now();
    {
        let mut tickets = node.parking_tickets();
        tickets.insert(id.clone(), ParkingTicket { plate: plate.clone(), paid_at: now });
        node.storage
            .save_parking(&tickets)
            .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")))?;
    }
    node.log(format!("оплачена парковка {plate} на {} ч", req.hours));
    let pending = {
        let inner = node.lock();
        inner.chain.pending_state(&inner.mempool)
    };
    let session = sessions(&node, &pending, now).into_iter().find(|s| s.id == id);
    Ok(Json(json!({ "id": id, "plate": plate, "session": session })))
}

#[derive(Deserialize)]
struct ListQuery {
    plate: Option<String>,
}

/// Парковки для панели. С `?plate=` — только эта машина (проверка охраной).
async fn list(State(node): State<Arc<Node>>, Query(q): Query<ListQuery>) -> ApiResult<Value> {
    let filter = match q.plate.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
        Some(raw) => Some(normalize_plate(raw).ok_or_else(|| bad_request("неверный госномер"))?),
        None => None,
    };
    let pending = {
        let inner = node.lock();
        inner.chain.pending_state(&inner.mempool)
    };
    let now = unix_now();
    let list: Vec<Value> = sessions(&node, &pending, now)
        .into_iter()
        .filter(|s| filter.is_none() || s.plate == filter)
        .map(|s| {
            let name = node.students().get(&s.student).map(|i| i.name.clone());
            let mut v = json!(s);
            v["name"] = json!(name);
            v
        })
        .collect();
    Ok(Json(json!({ "now": now, "plate": filter, "sessions": list })))
}

#[cfg(test)]
mod tests {
    use super::normalize_plate;

    #[test]
    fn plates_are_normalized() {
        assert_eq!(normalize_plate("123 abc 02").as_deref(), Some("123ABC02"));
        assert_eq!(normalize_plate("123-АВС-02").as_deref(), Some("123ABC02")); // кириллица
        assert_eq!(normalize_plate("12"), None);
        assert_eq!(normalize_plate("123ABC02!"), None);
        assert_eq!(normalize_plate("123ЖЖЖ02"), None);
    }
}
