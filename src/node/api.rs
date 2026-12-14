//! Открытое API: телефон студента или сотрудника, обозреватель и сведения о сети.

use std::sync::Arc;

use axum::extract::{Json, Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::Node;
use crate::block::Block;
use crate::keys::{is_valid_public_key, verify_signature};
use crate::lesson::CheckinError;
use crate::state::{BADGES, State as ChainState};
use crate::storage::PersonKind;
use crate::time::unix_now;
use crate::transaction::{SemesterPart, Transaction, TxPayload, checkin_message, order_code};
use crate::validation::{TxError, validate_chain};

pub fn routes() -> Router<Arc<Node>> {
    Router::new()
        .route("/api/info", get(info))
        .route("/api/status", get(status))
        .route("/api/chain", get(chain))
        .route("/api/chain/validate", get(validate))
        .route("/api/register", post(register))
        .route("/api/student/{key}", get(student))
        .route("/api/checkin", post(checkin))
        .route("/api/shop", get(shop))
        .route("/api/purchase", post(purchase))
        .route("/api/selftest", post(selftest))
}

// ---------- ошибки ----------

/// Ошибка API: статус и сообщение для человека, в JSON `{"error": "..."}`.
pub struct ApiError(pub StatusCode, pub String);

pub type ApiResult<T> = Result<Json<T>, ApiError>;

pub fn bad_request(message: impl Into<String>) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, message.into())
}

pub fn internal(e: anyhow::Error) -> ApiError {
    ApiError(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}"))
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}

impl From<TxError> for ApiError {
    fn from(e: TxError) -> Self {
        bad_request(e.to_string())
    }
}

impl From<CheckinError> for ApiError {
    fn from(e: CheckinError) -> Self {
        let status = match e {
            CheckinError::LessonNotFound => StatusCode::NOT_FOUND,
            _ => StatusCode::BAD_REQUEST,
        };
        ApiError(status, e.to_string())
    }
}

/// QR-код в SVG.
pub fn qr_svg(data: &str) -> String {
    use qrcode::render::svg;
    qrcode::QrCode::new(data.as_bytes())
        .map(|code| code.render::<svg::Color>().min_dimensions(320, 320).quiet_zone(true).build())
        .unwrap_or_default()
}

/// Внешний адрес узла для ссылок в QR: `public_url` из конфига, а если его
/// нет — адрес, по которому пришёл запрос (через туннель это HTTPS-адрес).
pub fn base_url(node: &Node, headers: &HeaderMap) -> String {
    if let Some(url) = &node.public_url {
        return url.clone();
    }
    let get = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    let host = get("x-forwarded-host")
        .or_else(|| get(header::HOST.as_str()))
        .map_or_else(|| format!("127.0.0.1:{}", node.port), str::to_owned);
    let proto = get("x-forwarded-proto").unwrap_or("http");
    format!("{proto}://{host}")
}

// ---------- сведения о сети и обозреватель ----------

async fn info(State(node): State<Arc<Node>>) -> Json<Value> {
    let g = &node.config.genesis;
    Json(json!({
        "node": node.name,
        "tenge_per_point": g.tenge_per_point,
        "roles": g.roles,
        "network_start": g.network_start,
        "slot_seconds": g.slot_seconds,
        "validators": g.validators,
        "teachers": g.teachers,
        "subjects": g.subjects,
        "semester_start": g.semester_start,
        "shop": node.config.shop.items,
        "parking": node.config.parking(),
        "parts": SemesterPart::ALL.map(|p| json!({ "id": p, "label": p.label(), "max": p.max_points() })),
        "deans": g.deans,
    }))
}

async fn status(State(node): State<Arc<Node>>) -> Json<Value> {
    let now_ms = crate::time::unix_now_ms();
    let slot = node.config.slot_at(now_ms / 1000);
    let (height, tip, mempool) = {
        let inner = node.lock();
        (inner.chain.tip().index, inner.chain.tip().hash.clone(), inner.mempool.len())
    };
    Json(json!({
        "node": node.name,
        "validator": node.validator.as_ref().map(|v| v.name()),
        "height": height,
        "tip": tip,
        "mempool": mempool,
        "slot": slot,
        "slot_owner": slot.map(|s| node.config.validator_for(s).name.clone()),
        "slot_ms_left": slot.map(|s| (node.config.slot_start(s + 1) * 1000).saturating_sub(now_ms)),
        "peers": node.peers.iter().map(|p| p.url.clone()).collect::<Vec<_>>(),
    }))
}

async fn chain(State(node): State<Arc<Node>>) -> Json<Vec<Block>> {
    Json(node.lock().chain.blocks().to_vec())
}

/// «Проверить цепочку»: проход от genesis с проверкой каждого блока.
async fn validate(State(node): State<Arc<Node>>) -> Json<Value> {
    let blocks = node.lock().chain.blocks().to_vec();
    match validate_chain(&blocks, &node.config, unix_now()) {
        Ok(_) => Json(json!({ "ok": true, "blocks": blocks.len() })),
        Err(e) => Json(json!({ "ok": false, "blocks": blocks.len(), "error": e.to_string() })),
    }
}

// ---------- регистрация ----------

#[derive(Deserialize)]
struct RegisterRequest {
    public_key: String,
    name: String,
    /// Номер студенческого или должность сотрудника.
    student_id: String,
    #[serde(default)]
    kind: PersonKind,
}

/// Заявка на регистрацию. В цепочку она попадёт, когда её подтвердят
/// в кабинете: студента — преподаватель или офис регистратора, сотрудника —
/// бухгалтерия.
async fn register(State(node): State<Arc<Node>>, Json(req): Json<RegisterRequest>) -> ApiResult<Value> {
    let name = req.name.trim();
    let student_id = req.student_id.trim();
    if !is_valid_public_key(&req.public_key) {
        return Err(bad_request("неверный публичный ключ"));
    }
    if name.is_empty() || name.chars().count() > 100 {
        return Err(bad_request("укажите имя (до 100 символов)"));
    }
    if student_id.is_empty() || student_id.chars().count() > 30 {
        let what = match req.kind {
            PersonKind::Student => "номер студенческого",
            PersonKind::Employee => "должность",
        };
        return Err(bad_request(format!("укажите: {what} (до 30 символов)")));
    }
    if node.lock().chain.state().is_person(&req.public_key) {
        return Err(bad_request("этот ключ уже зарегистрирован"));
    }
    let mut students = node.students();
    // Повторная заявка с тем же ключом обновляет имя, но не стирает профиль.
    let info = students.entry(req.public_key.clone()).or_default();
    info.name = name.to_owned();
    info.student_id = student_id.to_owned();
    info.kind = req.kind;
    info.requested_at = unix_now();
    node.storage
        .save_students(&students)
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")))?;
    node.log(format!("заявка на регистрацию: {name} ({student_id})"));
    Ok(Json(json!({ "status": "requested" })))
}

// ---------- страница студента ----------

#[derive(Serialize)]
struct HistoryView {
    amount: i64,
    description: String,
    marked: bool,
    time: Option<u64>,
    block: Option<u64>,
    pending: bool,
}

#[derive(Serialize)]
struct GradesView {
    subject: String,
    name: String,
    att1: Option<u32>,
    att2: Option<u32>,
    #[serde(rename = "final")]
    final_: Option<u32>,
    total: u32,
}

#[derive(Serialize)]
struct AttendanceView {
    subject: String,
    name: String,
    att1: usize,
    att2: usize,
    #[serde(rename = "final")]
    final_: usize,
    manual: usize,
}

#[derive(Serialize)]
pub struct OrderView {
    pub id: String,
    pub code: String,
    pub student: String,
    pub item: String,
    pub item_name: String,
    pub price: u64,
    pub time: Option<u64>,
    /// `pending` — ждёт блока, `paid` — в цепочке, `issued` — выдан.
    pub status: &'static str,
}

/// Заказы из состояния (с учётом очереди), новые сверху.
pub fn order_views(node: &Node, state: &ChainState, student: Option<&str>) -> Vec<OrderView> {
    let issued = node.issued();
    state
        .orders
        .iter()
        .rev()
        .filter(|o| student.is_none_or(|s| o.student == s))
        .map(|o| OrderView {
            id: o.id.clone(),
            code: order_code(&o.id),
            student: o.student.clone(),
            item: o.item.clone(),
            item_name: node.config.item_name(&o.item).to_owned(),
            price: o.price,
            time: o.at.map(|a| a.timestamp),
            status: match (o.at, issued.contains(&o.id)) {
                (None, _) => "pending",
                (Some(_), false) => "paid",
                (Some(_), true) => "issued",
            },
        })
        .collect()
}

/// Статус регистрации: в цепочке, ждёт блока, ждёт подтверждения, неизвестен.
pub fn registration_status(node: &Node, chain_state: &ChainState, pending: &ChainState, key: &str) -> &'static str {
    if chain_state.is_person(key) {
        "registered"
    } else if pending.migrations.contains_key(key) {
        "migrated"
    } else if pending.is_person(key) {
        "approving"
    } else if node.students().contains_key(key) {
        "requested"
    } else {
        "unknown"
    }
}

/// Операции по счёту, новые сверху.
pub fn history_view(state: &ChainState, account: &str, limit: usize) -> Value {
    let list = state.ledger.history.get(account).map(Vec::as_slice).unwrap_or_default();
    list.iter()
        .rev()
        .take(limit)
        .map(|h| {
            json!(HistoryView {
                amount: h.amount,
                description: h.description.clone(),
                marked: h.marked,
                time: h.at.map(|a| a.timestamp),
                block: h.at.map(|a| a.block),
                // Стартовый выпуск записан в genesis.json, а не в блоке.
                pending: h.at.is_none() && h.description != crate::state::INITIAL_ISSUE,
            })
        })
        .collect()
}

/// Расчётные листы сотрудника из выплаченных ведомостей, новые сверху.
fn payslips(state: &ChainState, key: &str) -> Vec<Value> {
    let mut cases: Vec<_> = state.cases.values().filter(|c| c.contract == "payroll").collect();
    cases.sort_by_key(|c| std::cmp::Reverse(c.number));
    cases
        .into_iter()
        .filter(|c| c.data["steps"][1]["state"] == "done")
        .filter_map(|c| {
            let mut row = c.data["rows"].as_array()?.iter().find(|r| r["key"] == key)?.clone();
            row["period"] = c.data["period"].clone();
            row["case"] = json!(c.id);
            Some(row)
        })
        .collect()
}

/// Баланс, история, оценки, посещаемость по частям семестра, заявки и заказы.
/// Всё это и так выводится из блокчейна. Имя и госномер — нет: их узел отдаёт
/// только владельцу ключа, который подписал запрос.
async fn student(
    State(node): State<Arc<Node>>,
    Path(key): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Value> {
    if !is_valid_public_key(&key) {
        return Err(bad_request("неверный публичный ключ"));
    }
    let owner = super::records::check_owner(&headers, &key).is_ok();
    let (chain_state, pending) = {
        let inner = node.lock();
        (inner.chain.state().clone(), inner.chain.pending_state(&inner.mempool))
    };
    let status = registration_status(&node, &chain_state, &pending, &key);
    let name = node.students().get(&key).filter(|_| owner).map(|s| s.name.clone());
    let kind = node.students().get(&key).map(|s| s.kind).unwrap_or_default();
    if !pending.is_person(&key) {
        return Ok(Json(json!({ "public_key": key, "name": name, "status": status, "kind": kind })));
    }
    // Сотрудник держит деньги и получает зарплату, но оценок у него нет.
    let nobody = crate::state::StudentState::default();
    let is_employee = pending.employees.contains(&key);
    let s = pending.student(&key).unwrap_or(&nobody);
    let purse = pending.ledger.purse(&key);

    let view = |c| super::cases::case_view(&node, &pending, c, &key, None);
    let mut mine: Vec<_> = pending.cases.values().filter(|c| c.applicant == key).collect();
    mine.sort_by_key(|c| std::cmp::Reverse(c.number));
    let cases: Vec<Value> = mine.into_iter().map(view).collect();
    // Выборы видят все студенты, а бюллетень у каждого свой. Идущие — сверху.
    let mut elections: Vec<_> =
        pending.cases.values().filter(|c| c.contract == "election" && !is_employee).collect();
    elections.sort_by_key(|c| (c.closed, std::cmp::Reverse(c.number)));
    let elections: Vec<Value> = elections.into_iter().map(view).collect();
    let subjects = &node.config.genesis.subjects;
    let grades: Vec<GradesView> = subjects
        .iter()
        .map(|subj| {
            let get = |p| s.grades.get(&(subj.id.clone(), p)).copied();
            let (att1, att2, final_) = (get(SemesterPart::Att1), get(SemesterPart::Att2), get(SemesterPart::Final));
            GradesView {
                subject: subj.id.clone(),
                name: subj.name.clone(),
                att1,
                att2,
                final_,
                total: [att1, att2, final_].iter().flatten().sum(),
            }
        })
        .collect();
    let attendance: Vec<AttendanceView> = subjects
        .iter()
        .map(|subj| {
            let visits: Vec<_> = s.visits.iter().filter(|v| v.subject == subj.id).collect();
            let count = |p| visits.iter().filter(|v| v.part == p).count();
            AttendanceView {
                subject: subj.id.clone(),
                name: subj.name.clone(),
                att1: count(SemesterPart::Att1),
                att2: count(SemesterPart::Att2),
                final_: count(SemesterPart::Final),
                manual: visits.iter().filter(|v| v.manual).count(),
            }
        })
        .collect();

    Ok(Json(json!({
        "public_key": key,
        "name": name,
        "status": status,
        "kind": if is_employee { PersonKind::Employee } else { PersonKind::Student },
        "balance": chain_state.balance(&key),
        "pending_balance": purse.total(),
        "free": purse.free,
        "marked": purse.marked,
        // Начислено, но в фонде университета пока нет денег.
        "waiting": pending.ledger.debts.iter().filter(|d| d.student == key).map(|d| d.amount).sum::<u64>(),
        "held": pending.cases.values().filter(|c| c.payer == key).map(|c| c.held.total()).sum::<u64>(),
        "next_nonce": pending.nonce(&key) + 1,
        "history": history_view(&pending, &key, 200),
        "cases": cases,
        "elections": elections,
        "documents": super::documents::list(&pending, &key),
        "payslips": payslips(&pending, &key),
        "grades": grades,
        "attendance": attendance,
        "orders": order_views(&node, &pending, Some(&key)),
        "parking": super::parking::sessions(&node, &pending, unix_now())
            .into_iter()
            .filter(|p| p.student == key)
            .map(|mut p| {
                p.plate = p.plate.filter(|_| owner);
                p
            })
            .collect::<Vec<_>>(),
        "badges": BADGES.iter().map(|b| json!({
            "id": b.id,
            "title": b.title,
            "description": b.description,
            "earned": s.badges.contains_key(b.id),
            "block": s.badges.get(b.id).copied().flatten().map(|l| l.block),
        })).collect::<Vec<_>>(),
        "assignments": student_assignments(&node, &pending, &key),
        // Сколько осталось товаров с ограниченным количеством.
        "remaining": node.config.shop.items.iter().filter_map(|i| {
            i.stock.map(|stock| (i.id.clone(), stock.saturating_sub(pending.sold.get(&i.id).copied().unwrap_or(0))))
        }).collect::<std::collections::BTreeMap<_, _>>(),
        "now": unix_now(),
    })))
}

/// Задания (ближайший дедлайн сверху) и сдачи этого студента.
fn student_assignments(node: &Node, state: &ChainState, key: &str) -> Vec<Value> {
    let mut list: Vec<_> = state.assignments.values().collect();
    list.sort_by_key(|a| std::cmp::Reverse(a.deadline));
    list.into_iter()
        .map(|a| {
            let submissions: Vec<Value> = state
                .submissions
                .iter()
                .filter(|x| x.assignment == a.id && x.student == key)
                .map(|x| json!({
                    "file_hash": x.file_hash,
                    "time": x.at.map(|l| l.timestamp),
                    "block": x.at.map(|l| l.block),
                    "on_time": x.on_time(a.deadline),
                }))
                .collect();
            json!({
                "id": a.id,
                "subject": node.config.subject_name(&a.subject),
                "title": a.title,
                "deadline": a.deadline,
                "submissions": submissions,
            })
        })
        .collect()
}

// ---------- отметка на паре ----------

#[derive(Deserialize)]
struct CheckinRequest {
    lesson_id: String,
    code: String,
    student: String,
    signature: String,
    /// Координаты телефона — нужны, если у пары включена геозона.
    #[serde(default)]
    location: Option<crate::lesson::GeoPoint>,
}

/// Подпись верна, студент зарегистрирован, пара открыта, код свежий,
/// студент ещё не отмечался. Отметка попадает в список пары, но пока
/// не в блокчейн.
async fn checkin(State(node): State<Arc<Node>>, Json(req): Json<CheckinRequest>) -> ApiResult<Value> {
    let message = checkin_message(&req.lesson_id, &req.code, &req.student);
    if !verify_signature(&req.student, message.as_bytes(), &req.signature) {
        return Err(bad_request("подпись недействительна"));
    }
    let registered = {
        let inner = node.lock();
        inner.chain.pending_state(&inner.mempool).is_registered(&req.student)
    };
    if !registered {
        return Err(bad_request("вы ещё не зарегистрированы: дождитесь подтверждения преподавателя"));
    }
    let subject = {
        let mut lessons = node.lessons();
        let lesson = lessons.get_mut(&req.lesson_id)?;
        lesson.checkin(&req.student, &req.code, &req.signature, req.location, unix_now())?;
        lesson.subject.clone()
    };
    let name = node.students().get(&req.student).map(|s| s.name.clone());
    node.log(format!(
        "отметка на паре {}: {}",
        req.lesson_id,
        name.as_deref().unwrap_or(&crate::short(&req.student))
    ));
    Ok(Json(json!({ "ok": true, "subject": node.config.subject_name(&subject) })))
}

// ---------- магазин ----------

async fn shop(State(node): State<Arc<Node>>) -> Json<Value> {
    Json(json!(node.config.shop.items))
}

#[derive(Deserialize)]
struct PurchaseRequest {
    student: String,
    item: String,
    price: u64,
    nonce: u64,
    signature: String,
}

/// Подписанная на телефоне покупка. Тенге уходят на счёт магазина, когда она
/// попадёт в блок; код заказа известен сразу.
async fn purchase(State(node): State<Arc<Node>>, Json(req): Json<PurchaseRequest>) -> ApiResult<Value> {
    let tx = Transaction {
        payload: TxPayload::Purchase {
            item: req.item,
            price: req.price,
            nonce: req.nonce,
        },
        signer: req.student,
        signature: req.signature,
    };
    let id = tx.id();
    if !node.submit_tx(tx)? {
        return Err(bad_request("эта покупка уже отправлена"));
    }
    Ok(Json(json!({ "order_id": id, "code": order_code(&id) })))
}

// ---------- самопроверка подписи на телефоне ----------

#[derive(Deserialize)]
struct SelftestRequest {
    public_key: String,
    message: String,
    signature: String,
}

/// Проверяет подпись, сделанную в браузере, тем же `ed25519-dalek`,
/// что и транзакции. Нужна, чтобы перед демо убедиться, что телефон умеет Ed25519.
async fn selftest(Json(req): Json<SelftestRequest>) -> Json<Value> {
    let ok = verify_signature(&req.public_key, req.message.as_bytes(), &req.signature);
    Json(json!({ "ok": ok }))
}
