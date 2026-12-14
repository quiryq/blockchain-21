//! Цифровой тенге на узле: сводка «сколько выпущено и где лежит», выпуск,
//! погашение, кассы контрактов, счета организаций, сотрудники и зарплата.

use std::sync::Arc;

use axum::Router;
use axum::extract::{Extension, Json, Path, Query, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use serde::Deserialize;
use serde_json::{Value, json};

use super::Node;
use super::api::{ApiResult, bad_request, base_url, history_view, qr_svg, registration_status};
use super::cabinet::Me;
use super::records::check_owner;
use crate::keys::is_valid_public_key;
use crate::money::{INSTITUTIONS, institution};
use crate::state::State as ChainState;
use crate::storage::PersonKind;
use crate::transaction::TxPayload;

pub fn routes() -> Router<Arc<Node>> {
    Router::new()
        .route("/api/money", get(money))
        .route("/api/pay-link", get(pay_link))
}

pub fn admin_routes() -> Router<Arc<Node>> {
    Router::new()
        .route("/api/admin/accounts", get(accounts))
        .route("/api/admin/issue", post(issue))
        .route("/api/admin/redeem", post(redeem))
        .route("/api/admin/contracts/{id}/fund", post(fund))
        .route("/api/admin/employees", get(employees))
        .route("/api/admin/employees/{key}/approve", post(approve_employee))
}

/// Где сейчас лежат все выпущенные тенге. Считается по подтверждённой цепочке.
pub fn summary(node: &Node, state: &ChainState) -> Value {
    let l = &state.ledger;
    let (mut free, mut marked, mut holders) = (0u64, 0u64, 0u32);
    for (account, purse) in &l.accounts {
        if institution(account).is_none() && purse.total() > 0 {
            free += purse.free;
            marked += purse.marked;
            holders += 1;
        }
    }
    json!({
        "rate": node.config.genesis.tenge_per_point,
        "issued": l.issued,
        "redeemed": l.redeemed,
        "circulating": l.issued - l.redeemed,
        "accounts": INSTITUTIONS.iter()
            .map(|(id, _, name)| json!({ "id": id, "name": name, "balance": l.balance(id) }))
            .collect::<Vec<_>>(),
        "people": { "count": holders, "free": free, "marked": marked },
        "held": state.cases.values().map(|c| c.held.total()).sum::<u64>(),
        "pools": state.contracts.values().map(|c| c.pool.total()).sum::<u64>(),
        "debts": { "count": l.debts.len(), "amount": l.debts.iter().map(|d| d.amount).sum::<u64>() },
        // Тот же инвариант проверяет каждый узел после каждого блока.
        "ok": state.money_is_conserved(),
    })
}

async fn money(State(node): State<Arc<Node>>) -> Json<Value> {
    let state = node.lock().chain.state().clone();
    Json(summary(&node, &state))
}

#[derive(Deserialize)]
struct PayLinkQuery {
    student: String,
}

/// Ссылка и QR «переведите мне». Имя владелец показывает сам, поэтому ссылку
/// получает только он. Оно стоит после `#`: браузер отправителя не передаёт
/// эту часть адреса ни узлу, ни туннелю.
async fn pay_link(
    State(node): State<Arc<Node>>,
    Query(q): Query<PayLinkQuery>,
    headers: HeaderMap,
) -> ApiResult<Value> {
    check_owner(&headers, &q.student)?;
    let name = node.students().get(&q.student).map(|i| i.name.clone()).unwrap_or_default();
    let name: String = name.bytes().map(|b| format!("%{b:02X}")).collect();
    let url = format!("{}/?pay={}#{name}", base_url(&node, &headers), q.student);
    Ok(Json(json!({ "url": url, "qr_svg": qr_svg(&url) })))
}

/// Счета, которыми распоряжается этот кабинет, и свой счёт сотрудника.
async fn accounts(State(node): State<Arc<Node>>, Extension(me): Me) -> Json<Value> {
    let state = node.pending_state();
    let view = |id: &str, name: &str| {
        let purse = state.ledger.purse(id);
        json!({
            "id": id,
            "name": name,
            "free": purse.free,
            "marked": purse.marked,
            "history": history_view(&state, id, 60),
        })
    };
    let mut list: Vec<Value> = INSTITUTIONS
        .iter()
        .filter(|(_, role, _)| me.has(role))
        .map(|(id, _, name)| view(id, name))
        .collect();
    if state.employees.contains(&me.public_key) {
        list.push(view(&me.public_key, "Мой счёт (зарплата)"));
    }
    Json(json!({
        "accounts": list,
        "issue_serial": state.ledger.issue_serial,
        "debts": state.ledger.debts.iter().map(|d| json!({
            "name": node.person_name(&d.student),
            "amount": d.amount,
            "reason": d.reason,
        })).collect::<Vec<_>>(),
    }))
}

#[derive(Deserialize)]
struct IssueRequest {
    amount: u64,
    basis: String,
}

/// Выпуск на счёт университета: «поступили обычные тенге — выпущено столько же
/// цифровых». Подписывает кабинет Нацбанка (модель).
async fn issue(State(node): State<Arc<Node>>, Extension(me): Me, Json(req): Json<IssueRequest>) -> ApiResult<Value> {
    me.require(&["issuer"])?;
    let serial = node.pending_state().ledger.issue_serial + 1;
    let tx_id = node.submit_as(&me, |_| TxPayload::Issue {
        amount: req.amount,
        serial,
        basis: req.basis.trim().to_owned(),
    })?;
    Ok(Json(json!({ "tx_id": tx_id, "serial": serial })))
}

#[derive(Deserialize)]
struct RedeemRequest {
    account: String,
    amount: u64,
}

async fn redeem(State(node): State<Arc<Node>>, Extension(me): Me, Json(req): Json<RedeemRequest>) -> ApiResult<Value> {
    let tx_id = node.submit_as(&me, |nonce| TxPayload::Redeem {
        account: req.account,
        amount: req.amount,
        nonce,
    })?;
    Ok(Json(json!({ "tx_id": tx_id })))
}

#[derive(Deserialize)]
struct FundRequest {
    amount: u64,
}

async fn fund(
    State(node): State<Arc<Node>>,
    Extension(me): Me,
    Path(contract): Path<String>,
    Json(req): Json<FundRequest>,
) -> ApiResult<Value> {
    let tx_id = node.submit_as(&me, |nonce| TxPayload::FundContract {
        contract,
        amount: req.amount,
        nonce,
    })?;
    Ok(Json(json!({ "tx_id": tx_id })))
}

// ---------- сотрудники ----------

/// Последнее начисление сотруднику: подставляется в новую ведомость.
fn last_gross(state: &ChainState, key: &str) -> Option<u64> {
    state
        .cases
        .values()
        .filter(|c| c.contract == "payroll")
        .filter_map(|c| {
            let row = c.data["rows"].as_array()?.iter().find(|r| r["key"] == key)?;
            Some((c.at.map_or(u64::MAX, |a| a.timestamp), row["gross"].as_u64()?))
        })
        .max()
        .map(|(_, gross)| gross)
}

/// Заявки сотрудников, уже оформленные, и владельцы кабинетов, которых ещё
/// нет в ведомости.
async fn employees(State(node): State<Arc<Node>>, Extension(me): Me) -> ApiResult<Value> {
    me.require(&["accountant", "rector"])?;
    let (chain_state, pending) = node.states();
    let g = &node.config.genesis;
    let staff = g
        .teachers
        .iter()
        .map(|t| &t.public_key)
        .chain(g.deans.iter().map(|d| &d.public_key))
        .chain(g.roles.iter().filter(|r| r.role != "issuer").map(|r| &r.public_key));
    let mut keys: Vec<String> = node
        .students()
        .iter()
        .filter(|(_, i)| i.kind == PersonKind::Employee)
        .map(|(k, _)| k.clone())
        .chain(pending.employees.iter().cloned())
        .chain(staff.cloned())
        .collect();
    keys.sort();
    keys.dedup();
    let mut list: Vec<Value> = keys
        .iter()
        .map(|key| {
            let info = node.students().get(key).cloned();
            let staff = node.config.staff_name(key).is_some();
            let status = match registration_status(&node, &chain_state, &pending, key) {
                "unknown" if staff => "staff",
                s => s,
            };
            json!({
                "key": key,
                "name": node.person_name(key),
                "position": info.map(|i| i.student_id).filter(|p| !p.is_empty()),
                "status": status,
                "balance": chain_state.balance(key),
                "gross": last_gross(&pending, key),
            })
        })
        .collect();
    list.sort_by_key(|s| {
        let order = match s["status"].as_str() {
            Some("requested") => 0,
            Some("staff") => 2,
            _ => 1,
        };
        (order, s["name"].as_str().unwrap_or("").to_owned())
    });
    Ok(Json(json!(list)))
}

/// Бухгалтерия оформляет сотрудника: с этого момента ключу можно платить.
async fn approve_employee(State(node): State<Arc<Node>>, Extension(me): Me, Path(key): Path<String>) -> ApiResult<Value> {
    if !is_valid_public_key(&key) {
        return Err(bad_request("неверный публичный ключ"));
    }
    let known = node.config.staff_name(&key).is_some()
        || node.students().get(&key).is_some_and(|i| i.kind == PersonKind::Employee);
    if !known {
        return Err(bad_request("заявки сотрудника с таким ключом нет"));
    }
    let tx_id = node.submit_as(&me, |_| TxPayload::RegisterEmployee { employee: key })?;
    Ok(Json(json!({ "tx_id": tx_id })))
}
