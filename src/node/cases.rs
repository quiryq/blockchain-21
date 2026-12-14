//! Смарт-контракты на узле: каталог контрактов с кодом, дела (заявки),
//! входящие кабинетов, развёртывание новых версий.
//!
//! Правила здесь не проверяются: их проверяет сам контракт, и делает это
//! каждый узел сети. Узел только показывает дела, подписывает действия ключом
//! кабинета и хранит то, чему в блокчейне не место, — комментарии и имена.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::Router;
use axum::extract::{Extension, Json, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use serde::Deserialize;
use serde_json::{Value, json};

use super::Node;
use super::api::{ApiError, ApiResult, bad_request, internal};
use super::cabinet::{Cabinet, Me, role_name};
use crate::contract::{Case, Contract, LIBRARY};
use crate::state::State as ChainState;
use crate::storage::{PersonKind, PrivateFields};
use crate::transaction::{Args, Transaction, TxPayload, case_id, text_hash};

/// Сколько закрытых дел показывать в кабинете.
const CLOSED_LIMIT: usize = 60;

pub fn routes() -> Router<Arc<Node>> {
    Router::new()
        .route("/api/contracts", get(contracts))
        .route("/api/contracts/{id}", get(contract))
        .route("/api/cases/{id}", get(case))
        .route("/api/tx", post(submit))
}

pub fn admin_routes() -> Router<Arc<Node>> {
    Router::new()
        .route("/api/admin/cases", get(cabinet_cases).post(open_case))
        .route("/api/admin/cases/{id}/{action}", post(call_case))
        .route("/api/admin/contracts", post(deploy))
        .route("/api/admin/contracts/standard", post(deploy_standard))
}

// ---------- контракты ----------

fn contract_view(node: &Node, state: &ChainState, c: &Contract) -> Value {
    let v = c.current();
    let info = state.contract_info(&c.id).unwrap_or_default();
    json!({
        "id": c.id,
        "title": v.title,
        "group": info["group"],
        "icon": info["icon"],
        "who": info["who"],
        "summary": info["summary"],
        "fields": info["fields"],
        // Параметры с подписями из кода и действующими значениями.
        "params": info["params"].as_array().into_iter().flatten().map(|p| json!({
            "id": p["id"],
            "label": p["label"],
            "value": p["id"].as_str().and_then(|id| v.params.get(id)),
        })).collect::<Vec<_>>(),
        "pool": c.pool.total(),
        "cases": state.cases.values().filter(|x| x.contract == c.id).count(),
        "version": c.versions.len(),
        "author": node.person_name(&v.author),
        "block": v.at.map(|a| a.block),
        "time": v.at.map(|a| a.timestamp),
        "code_hash": text_hash(&v.code),
    })
}

async fn contracts(State(node): State<Arc<Node>>) -> Json<Value> {
    let state = node.pending_state();
    Json(state.contracts.values().map(|c| contract_view(&node, &state, c)).collect())
}

/// Контракт целиком, с кодом всех версий.
async fn contract(State(node): State<Arc<Node>>, Path(id): Path<String>) -> ApiResult<Value> {
    let state = node.pending_state();
    let c = state
        .contracts
        .get(&id)
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "такого контракта в сети нет".into()))?;
    let mut view = contract_view(&node, &state, c);
    view["code"] = json!(c.current().code);
    view["versions"] = c
        .versions
        .iter()
        .enumerate()
        .rev()
        .map(|(i, v)| {
            json!({
                "version": i + 1,
                "author": node.person_name(&v.author),
                "block": v.at.map(|a| a.block),
                "time": v.at.map(|a| a.timestamp),
                "code_hash": text_hash(&v.code),
                "params": v.params,
            })
        })
        .collect();
    Ok(Json(view))
}

#[derive(Deserialize)]
struct DeployRequest {
    id: String,
    code: String,
    #[serde(default)]
    params: Args,
}

/// Новый контракт или новая версия. Подписывает ректорат: сеть проверит роль
/// и то, что код компилируется.
async fn deploy(State(node): State<Arc<Node>>, Extension(me): Me, Json(req): Json<DeployRequest>) -> ApiResult<Value> {
    let tx_id = node.submit_as(&me, |nonce| TxPayload::DeployContract {
        id: req.id,
        code: req.code,
        params: req.params,
        nonce,
    })?;
    Ok(Json(json!({ "tx_id": tx_id })))
}

#[derive(Default, Deserialize)]
struct StandardRequest {
    /// Контракт → параметры, которые отличаются от значений в коде.
    #[serde(default)]
    params: BTreeMap<String, Args>,
}

/// Разворачивает стандартные контракты, которых в сети ещё нет.
async fn deploy_standard(
    State(node): State<Arc<Node>>,
    Extension(me): Me,
    Json(mut req): Json<StandardRequest>,
) -> ApiResult<Value> {
    me.require(&["rector"])?;
    let state = node.pending_state();
    let mut deployed = Vec::new();
    for (id, code) in LIBRARY {
        if state.contracts.contains_key(id) {
            continue;
        }
        node.submit_as(&me, |nonce| TxPayload::DeployContract {
            id: id.to_owned(),
            code: code.replace("\r\n", "\n"),
            params: req.params.remove(id).unwrap_or_default(),
            nonce,
        })?;
        deployed.push(id);
    }
    Ok(Json(json!({ "deployed": deployed })))
}

// ---------- дела ----------

/// Дело для показа. `staff` — смотрит кабинет: ему видны имя заявителя,
/// поля вне блокчейна и доступные действия.
pub fn case_view(node: &Node, state: &ChainState, case: &Case, viewer: &str, staff: Option<&Cabinet>) -> Value {
    let contract = &state.contracts[&case.contract];
    let version = &contract.versions[case.version];
    let info = state.contract_info(&case.contract).unwrap_or_default();
    let steps: Vec<Value> = case.data["steps"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|s| {
            json!({
                "role": role_name(s["role"].as_str().unwrap_or("")),
                "state": s["state"],
                "note": s["note"],
            })
        })
        .collect();
    let log: Vec<Value> = case
        .log
        .iter()
        .map(|e| {
            let by = if e.by.is_empty() {
                "контракт, по сроку".to_owned()
            } else if let Some(name) = node.config.staff_name(&e.by) {
                name.to_owned()
            } else if e.by == case.applicant {
                "заявитель".to_owned()
            } else {
                crate::short(&e.by)
            };
            json!({ "text": e.text, "by": by, "time": e.at.map(|a| a.timestamp), "block": e.at.map(|a| a.block) })
        })
        .collect();
    let mut data = case.data.clone();
    if case.contract == "election" {
        election_data(&mut data, viewer);
    }
    let title = case.data["title"].as_str().unwrap_or(&version.title);
    let mut view = json!({
        "id": case.id,
        "contract": case.contract,
        "contract_title": version.title,
        "version": case.version + 1,
        "icon": info["icon"],
        "title": title,
        "subject": case.data["subject"].as_str().map(|s| node.config.subject_name(s)),
        "applicant": case.applicant,
        "status": case.status,
        "steps": steps,
        "log": log,
        "held": case.held.total(),
        "deadline": case.deadline,
        "closed": case.closed,
        "document": case.data["document"],
        "pending": case.at.is_none(),
        "time": case.at.map(|a| a.timestamp),
        "block": case.at.map(|a| a.block),
        "data": data,
        "actions": state.case_actions(&node.config, &case.id, viewer),
    });
    if let Some(me) = staff.filter(|me| may_see_private(node, case, me)) {
        let person = node.students().get(&case.applicant).cloned();
        view["applicant_name"] = json!(node.person_name(&case.applicant));
        view["applicant_number"] = json!(person.map(|i| i.student_id));
        if let Some(p) = node.private().get(&case.id) {
            view["private"] = json!(private_labels(&p.fields, &info["fields"]));
            // Совпадает ли то, что лежит на узле, с хешем в блокчейне.
            view["private_ok"] = json!(case_args_hash(node, &case.id).is_none_or(|h| h == p.hash()));
            if let Some(invite) = p.fields.get("invite").filter(|_| me.has("rector")) {
                view["invite"] = json!(invite);
            }
        }
        if let Some(rows) = view["data"]["rows"].as_array_mut().filter(|_| case.contract == "payroll") {
            for row in rows {
                row["name"] = json!(node.person_name(row["key"].as_str().unwrap_or("")));
            }
        }
    }
    view
}

/// Поля вне блокчейна с подписями из формы: `[["Комментарий", "…"]]`.
fn private_labels(fields: &Args, form: &Value) -> Vec<(String, String)> {
    fields
        .iter()
        .filter(|(id, v)| id.as_str() != "invite" && !v.is_empty())
        .map(|(id, value)| {
            let label = form
                .as_array()
                .into_iter()
                .flatten()
                .find(|f| f["id"] == id.as_str())
                .and_then(|f| f["label"].as_str())
                .map_or(id.as_str(), |l| l.split(" (в блокчейн").next().unwrap_or(l));
            (label.to_owned(), value.clone())
        })
        .collect()
}

/// `private_hash` из транзакции, которая открыла дело.
fn case_args_hash(node: &Node, id: &str) -> Option<String> {
    let inner = node.lock();
    inner
        .chain
        .blocks()
        .iter()
        .flat_map(|b| &b.transactions)
        .chain(&inner.mempool)
        .find_map(|tx| match &tx.payload {
            TxPayload::OpenCase { args, .. } if case_id(&tx.id()) == id => args.get("private_hash").cloned(),
            _ => None,
        })
}

/// В выборах вместо списка всех бюллетеней — счётчики и бюллетень смотрящего.
fn election_data(data: &mut Value, viewer: &str) {
    let mine = data["ballots"].get(viewer).cloned().unwrap_or(Value::Null);
    let count = |v: &Value| v.as_object().map_or(0, |m| m.len());
    let (ballots, used) = (count(&data["ballots"]), count(&data["used"]));
    data["ballots"] = json!(ballots);
    data["used"] = json!(used);
    data["my_ballot"] = mine;
}

/// Имя и комментарии заявителя видят только те, кто участвует в деле.
/// Офис регистратора — все дела студентов, но не зарплату и меморандумы.
fn may_see_private(node: &Node, case: &Case, me: &Cabinet) -> bool {
    let of_student = node.students().get(&case.applicant).is_some_and(|i| i.kind == PersonKind::Student);
    if (me.has("dean") && of_student) || case.applicant == me.public_key || (case.contract == "payroll" && me.has("rector")) {
        return true;
    }
    let teaches = case.data["subject"]
        .as_str()
        .is_none_or(|s| node.config.teaches(&me.public_key, s));
    case.data["steps"].as_array().into_iter().flatten().any(|s| {
        let role = s["role"].as_str().unwrap_or("");
        me.has(role) && (role != "teacher" || teaches)
    })
}

/// Дела, в которых сейчас ждут именно этот кабинет.
pub fn inbox_ids(node: &Node, state: &ChainState, me: &Cabinet) -> Vec<String> {
    state
        .cases
        .values()
        .filter(|c| !c.closed && is_waiting(c))
        .filter(|c| !state.case_actions(&node.config, &c.id, &me.public_key).is_empty())
        .map(|c| c.id.clone())
        .collect()
}

/// Ждёт ли дело решения. У действующего меморандума или заселения кнопки тоже
/// есть («прекратить», «выселить»), но это не входящие.
fn is_waiting(case: &Case) -> bool {
    case.data["steps"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|s| matches!(s["state"].as_str(), Some("wait" | "debt")) && s["role"] != "partner")
}

#[derive(Deserialize)]
struct CaseQuery {
    viewer: Option<String>,
}

/// Дело открыто всем: имён и комментариев в нём нет.
async fn case(
    State(node): State<Arc<Node>>,
    Path(id): Path<String>,
    Query(q): Query<CaseQuery>,
) -> ApiResult<Value> {
    let state = node.pending_state();
    let case = state
        .cases
        .get(&id)
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "такого дела нет".into()))?;
    Ok(Json(case_view(&node, &state, case, q.viewer.as_deref().unwrap_or(""), None)))
}

/// Входящие кабинета и все дела, где он участвует, новые сверху.
async fn cabinet_cases(State(node): State<Arc<Node>>, Extension(me): Me) -> Json<Value> {
    let state = node.pending_state();
    let inbox = inbox_ids(&node, &state, &me);
    let mut related: Vec<&Case> = state
        .cases
        .values()
        .filter(|c| inbox.contains(&c.id) || may_see_private(&node, c, &me) || c.applicant == me.public_key)
        .collect();
    related.sort_by_key(|c| std::cmp::Reverse(c.number));
    let mut closed = 0;
    let cases: Vec<Value> = related
        .into_iter()
        .filter(|c| {
            closed += usize::from(c.closed);
            !c.closed || closed <= CLOSED_LIMIT
        })
        .map(|c| {
            let mut v = case_view(&node, &state, c, &me.public_key, Some(&me));
            v["inbox"] = json!(inbox.contains(&c.id));
            v
        })
        .collect();
    Json(json!({ "cases": cases, "inbox": inbox.len() }))
}

#[derive(Deserialize)]
struct OpenRequest {
    contract: String,
    #[serde(default)]
    args: Args,
}

/// Новое дело от имени кабинета: ведомость, приказ, меморандум, выборы.
async fn open_case(
    State(node): State<Arc<Node>>,
    Extension(me): Me,
    headers: HeaderMap,
    Json(mut req): Json<OpenRequest>,
) -> ApiResult<Value> {
    let mut private = None;
    if req.contract == "election" && !req.args.contains_key("n") {
        me.require(&["election"])?;
        let n = node.new_election_key().await?;
        req.args.insert("n".into(), n);
    }
    if req.contract == "memorandum" && req.args.get("kind").is_some_and(|k| k == "memo") {
        // Секрет приглашения знает только ссылка для партнёра, в блокчейн
        // уходит его хеш.
        let invite = hex::encode(rand::random::<[u8; 16]>());
        req.args.insert("invite_hash".into(), text_hash(&invite));
        private = Some(PrivateFields {
            salt: String::new(),
            fields: [("invite".to_owned(), invite)].into(),
        });
    }
    let tx_id = node.submit_as(&me, |nonce| TxPayload::OpenCase {
        contract: req.contract,
        args: req.args,
        nonce,
    })?;
    let id = case_id(&tx_id);
    let invite_url = private.as_ref().map(|p| {
        let base = super::api::base_url(&node, &headers);
        format!("{base}/partner?c={id}#{}", p.fields["invite"])
    });
    if let Some(p) = private {
        node.save_private(&id, p)?;
    }
    Ok(Json(json!({ "case": id, "invite_url": invite_url })))
}

async fn call_case(
    State(node): State<Arc<Node>>,
    Extension(me): Me,
    Path((case, action)): Path<(String, String)>,
    Json(args): Json<Args>,
) -> ApiResult<Value> {
    let tx_id = node.submit_as(&me, |nonce| TxPayload::CallCase { case, action, args, nonce })?;
    Ok(Json(json!({ "tx_id": tx_id })))
}

// ---------- транзакции с телефона ----------

#[derive(Deserialize)]
struct SubmitRequest {
    tx: Transaction,
    #[serde(default)]
    private: Option<PrivateFields>,
}

/// Готовая транзакция, подписанная на телефоне: заявка, голос, перевод.
/// Поля, которым в блокчейне не место, приходят рядом — узел сверяет их
/// с хешем внутри транзакции и оставляет у себя.
async fn submit(State(node): State<Arc<Node>>, Json(req): Json<SubmitRequest>) -> ApiResult<Value> {
    let expected = match &req.tx.payload {
        TxPayload::OpenCase { args, .. } => args.get("private_hash").cloned(),
        _ => None,
    };
    let private = match (expected, req.private) {
        (Some(hash), Some(p)) if p.hash() == hash => Some(p),
        (None, None) => None,
        _ => return Err(bad_request("поля заявки не совпадают с их хешем")),
    };
    let id = req.tx.id();
    let opens_case = matches!(req.tx.payload, TxPayload::OpenCase { .. });
    if !node.submit_tx(req.tx)? {
        return Err(bad_request("эта операция уже отправлена"));
    }
    let case = opens_case.then(|| case_id(&id));
    if let (Some(case), Some(p)) = (&case, private) {
        node.save_private(case, p)?;
    }
    Ok(Json(json!({ "id": id, "case": case })))
}

impl Node {
    fn save_private(&self, case: &str, fields: PrivateFields) -> Result<(), ApiError> {
        let mut all = self.private();
        all.insert(case.to_owned(), fields);
        self.storage.save_private(&all).map_err(internal)
    }
}
