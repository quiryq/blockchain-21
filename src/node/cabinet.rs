//! Кабинеты сотрудников: у каждой роли свой вход, свой пароль и свой ключ.
//!
//! Действие в кабинете подписывает ключ именно этого кабинета, поэтому «две
//! подписи» в контракте — это действительно два разных человека.
//!
//! Вход через форму (cookie-сессия) или HTTP Basic (`login:password`) — для
//! скриптов. Одна сессия может открыть несколько кабинетов: какой из них нужен
//! запросу, говорит заголовок `x-cabinet`. Так в соседних вкладках браузера
//! спокойно живут бухгалтерия и ректорат.
//!
//! Через туннель узел виден всему интернету, поэтому по умолчанию кабинеты
//! открываются только с этого же компьютера (`remote_cabinets` в `node.toml`).

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use anyhow::bail;
use axum::Router;
use axum::extract::{Extension, Json, Query, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::Deserialize;
use serde_json::{Value, json};

use super::Node;
use super::api::{ApiError, ApiResult, bad_request};
use crate::config::{CabinetConfig, ChainConfig, ROLES};
use crate::keys::KeyPair;
use crate::money::INSTITUTIONS;
use crate::transaction::{Transaction, TxPayload, text_hash};

const COOKIE: &str = "unicoin_session";

pub struct Cabinet {
    pub login: String,
    password_hash: String,
    pub key: KeyPair,
    pub public_key: String,
    pub title: String,
    pub roles: Vec<&'static str>,
}

/// Кабинет, от имени которого выполняется запрос.
pub type Me = Extension<Arc<Cabinet>>;

/// Название роли для людей.
pub fn role_name(role: &str) -> &str {
    match role {
        "teacher" => "Преподаватель",
        "dean" => "Офис регистратора",
        "partner" => "Партнёр",
        _ => ROLES.iter().find(|(id, _)| *id == role).map_or(role, |(_, name)| name),
    }
}

impl Cabinet {
    pub fn load(config: &CabinetConfig, chain: &ChainConfig) -> anyhow::Result<Self> {
        let key = KeyPair::load(&config.key)?;
        let public_key = key.public_key();
        let roles: Vec<&'static str> = ["teacher", "dean"]
            .into_iter()
            .chain(ROLES.iter().map(|(id, _)| *id))
            .filter(|role| chain.has_role(&public_key, role))
            .collect();
        if roles.is_empty() {
            bail!("ключа кабинета «{}» ({}) нет в genesis.json", config.login, key.name());
        }
        Ok(Cabinet {
            login: config.login.clone(),
            password_hash: text_hash(&config.password),
            title: key.name().to_owned(),
            key,
            public_key,
            roles,
        })
    }

    pub fn has(&self, role: &str) -> bool {
        self.roles.contains(&role)
    }

    /// Пускает дальше, только если у кабинета есть одна из ролей.
    pub fn require(&self, roles: &[&str]) -> Result<(), ApiError> {
        if roles.iter().any(|r| self.has(r)) {
            return Ok(());
        }
        let names: Vec<&str> = roles.iter().map(|r| role_name(r)).collect();
        Err(ApiError(
            StatusCode::FORBIDDEN,
            format!("это действие доступно в кабинете: {}", names.join(", ")),
        ))
    }
}

pub fn routes() -> Router<Arc<Node>> {
    Router::new()
        .route("/api/cabinets", get(list))
        .route("/api/login", post(login))
        .route("/api/logout", post(logout))
}

pub fn admin_routes() -> Router<Arc<Node>> {
    Router::new()
        .route("/api/admin/me", get(me))
        .route("/api/admin/qr", get(qr))
}

/// Запрос пришёл через туннель: cloudflared и ngrok добавляют эти заголовки
/// сами, убрать их снаружи нельзя.
fn is_remote(headers: &HeaderMap) -> bool {
    ["x-forwarded-for", "x-forwarded-host", "cf-connecting-ip", "forwarded"]
        .iter()
        .any(|h| headers.contains_key(*h))
}

fn session_token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|c| c.trim().strip_prefix(COOKIE)?.strip_prefix('='))
}

impl Node {
    fn cabinet(&self, login: &str) -> Option<&Arc<Cabinet>> {
        self.cabinets.iter().find(|c| c.login == login)
    }

    /// Кабинет с ролью `role` на этом узле.
    pub(super) fn cabinet_with(&self, role: &str) -> Option<&Arc<Cabinet>> {
        self.cabinets.iter().find(|c| c.has(role))
    }

    fn check_password(&self, login: &str, password: &str) -> Option<&Arc<Cabinet>> {
        // Сравниваются хеши: время сравнения ничего не говорит о пароле.
        self.cabinet(login).filter(|c| c.password_hash == text_hash(password))
    }

    fn open_cabinets(&self, headers: &HeaderMap) -> BTreeSet<String> {
        session_token(headers)
            .and_then(|t| self.sessions().get(t).cloned())
            .unwrap_or_default()
    }

    /// Подписывает транзакцию ключом кабинета и отправляет в сеть.
    /// `payload` получает следующий номер операции этого ключа.
    pub(super) fn submit_as(&self, me: &Cabinet, payload: impl FnOnce(u64) -> TxPayload) -> Result<String, ApiError> {
        let tx = {
            // Номер и постановка в очередь — под одной блокировкой: два
            // одновременных запроса не получат один и тот же номер.
            let mut inner = self.lock();
            let pending = inner.chain.pending_state(&inner.mempool);
            let tx = Transaction::signed(payload(pending.nonce(&me.public_key) + 1), &me.key);
            if inner.mempool.iter().any(|t| t.id() == tx.id()) {
                return Err(bad_request("такая транзакция уже ждёт в очереди"));
            }
            crate::validation::validate_tx(&tx, &pending, &self.config)?;
            inner.mempool.push(tx.clone());
            tx
        };
        self.broadcast("/p2p/tx", &tx);
        let id = tx.id();
        self.log(format!("{}: {} {}", me.title, tx.kind(), &id[..8]));
        Ok(id)
    }
}

/// Пускает только в кабинет, который открыт этой сессией или паролем Basic.
pub async fn auth(State(node): State<Arc<Node>>, mut req: Request, next: Next) -> Response {
    let headers = req.headers();
    if is_remote(headers) && !node.remote_cabinets {
        return remote_blocked().into_response();
    }
    let basic = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Basic "))
        .and_then(|b| BASE64.decode(b.trim()).ok())
        .and_then(|b| String::from_utf8(b).ok());
    let cabinet = match basic.as_deref().and_then(|s| s.split_once(':')) {
        Some((login, password)) => node.check_password(login, password).cloned(),
        None => {
            let open = node.open_cabinets(headers);
            // Ссылка на скачивание не умеет посылать заголовок, поэтому
            // кабинет можно указать и в адресе: ?cabinet=dean.
            let from_query = req.uri().query().and_then(|q| q.split('&').find_map(|p| p.strip_prefix("cabinet=")));
            let wanted = headers.get("x-cabinet").and_then(|v| v.to_str().ok()).or(from_query);
            wanted.filter(|w| open.contains(*w)).and_then(|w| node.cabinet(w)).cloned()
        }
    };
    match cabinet {
        Some(c) => {
            req.extensions_mut().insert(c);
            next.run(req).await
        }
        None => ApiError(StatusCode::UNAUTHORIZED, "войдите в кабинет".into()).into_response(),
    }
}

fn remote_blocked() -> ApiError {
    ApiError(
        StatusCode::FORBIDDEN,
        "кабинеты открываются только на компьютере университета: \
         через туннель узел виден всему интернету (remote_cabinets в node.toml)"
            .into(),
    )
}

/// Кабинеты этого узла и какие из них уже открыты в этой сессии.
async fn list(State(node): State<Arc<Node>>, headers: HeaderMap) -> Json<Value> {
    let blocked = is_remote(&headers) && !node.remote_cabinets;
    let open = node.open_cabinets(&headers);
    let cabinets: Vec<Value> = node
        .cabinets
        .iter()
        .filter(|_| !blocked)
        .map(|c| {
            json!({
                "login": c.login,
                "title": c.title,
                "roles": c.roles,
                "open": open.contains(&c.login),
            })
        })
        .collect();
    Json(json!({ "node": node.name, "remote_blocked": blocked, "cabinets": cabinets }))
}

#[derive(Deserialize)]
struct LoginRequest {
    login: String,
    password: String,
}

async fn login(
    State(node): State<Arc<Node>>,
    headers: HeaderMap,
    Json(req): Json<LoginRequest>,
) -> Result<Response, ApiError> {
    if is_remote(&headers) && !node.remote_cabinets {
        return Err(remote_blocked());
    }
    if node.check_password(&req.login, &req.password).is_none() {
        // Пауза мешает перебирать пароли.
        tokio::time::sleep(Duration::from_millis(700)).await;
        return Err(ApiError(StatusCode::UNAUTHORIZED, "неверный пароль".into()));
    }
    let token = session_token(&headers)
        .filter(|t| node.sessions().contains_key(*t))
        .map_or_else(|| hex::encode(rand::random::<[u8; 32]>()), str::to_owned);
    node.sessions().entry(token.clone()).or_default().insert(req.login.clone());
    node.log(format!("вход в кабинет {}", req.login));
    let cookie = format!("{COOKIE}={token}; Path=/; HttpOnly; SameSite=Strict");
    Ok(([(header::SET_COOKIE, cookie)], Json(json!({ "ok": true }))).into_response())
}

async fn logout(State(node): State<Arc<Node>>, headers: HeaderMap) -> Json<Value> {
    if let Some(token) = session_token(&headers) {
        node.sessions().remove(token);
    }
    Json(json!({ "ok": true }))
}

/// Кто я: роли, предметы, счета под управлением, сколько дел ждёт.
async fn me(State(node): State<Arc<Node>>, Extension(me): Me) -> ApiResult<Value> {
    let state = node.pending_state();
    Ok(Json(json!({
        "login": me.login,
        "title": me.title,
        "key": me.public_key,
        "roles": me.roles,
        "role_names": me.roles.iter().map(|r| role_name(r)).collect::<Vec<_>>(),
        "subjects": node.config.genesis.subjects.iter()
            .filter(|s| node.config.teaches(&me.public_key, &s.id))
            .map(|s| &s.id)
            .collect::<Vec<_>>(),
        "accounts": INSTITUTIONS.iter()
            .filter(|(_, role, _)| me.has(role))
            .map(|(id, _, _)| id)
            .collect::<Vec<_>>(),
        "employee": state.employees.contains(&me.public_key),
        "inbox": super::cases::inbox_ids(&node, &state, &me).len(),
    })))
}

#[derive(Deserialize)]
struct QrQuery {
    data: String,
}

/// QR для ссылок, которые показывает кабинет: приглашение партнёру, проверка
/// меморандума.
async fn qr(Query(q): Query<QrQuery>) -> ApiResult<Value> {
    if q.data.len() > 500 {
        return Err(bad_request("слишком длинная ссылка"));
    }
    Ok(Json(json!({ "qr_svg": super::api::qr_svg(&q.data) })))
}
