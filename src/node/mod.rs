//! Узел сети: HTTP API на `axum`, раздача страниц, таймер слотов PoA
//! и синхронизация с соседями.
//!
//! - любая транзакция, попавшая на узел, проверяется и рассылается соседям
//!   (`POST /p2p/tx`);
//! - в свой слот валидатор собирает блок из очереди, подписывает его
//!   и рассылает (`POST /p2p/block`);
//! - при старте, раз в 30 секунд и при блоке, который не стыкуется с нашей
//!   цепочкой, узел забирает `GET /p2p/chain` у соседей и оставляет самую
//!   длинную корректную цепочку. Транзакции из проигравшей ветки
//!   возвращаются в очередь.

mod academic;
mod admin;
mod api;
mod cabinet;
mod cases;
mod documents;
mod elections;
mod finance;
mod parking;
mod records;
mod stats;
mod web;

use std::collections::{BTreeSet, HashMap};
use std::fmt::Display;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use anyhow::{Context, bail};
use axum::Router;
use axum::extract::{Json, State};
use axum::http::StatusCode;
use axum::middleware;
use axum::routing::{get, post};
use tokio::net::TcpListener;
use tokio::sync::mpsc;

use crate::blind::ElectionKey;
use crate::block::Block;
use crate::chain::Blockchain;
use crate::config::{ChainConfig, NodeConfig};
use crate::keys::KeyPair;
use crate::lesson::Lessons;
use crate::storage::{CorrectionRequest, ParkingTickets, PrivateCases, Storage, Students};
use crate::time::{unix_now, unix_now_ms};
use crate::state::State as ChainState;
use crate::transaction::{Transaction, TxPayload};
use crate::validation::{TxError, validate_tx};

use cabinet::Cabinet;

/// Как часто узел сверяет цепочку с соседями, даже если всё спокойно.
const SYNC_INTERVAL: Duration = Duration::from_secs(30);
/// Блок не собирается, если до конца слота осталось меньше этого:
/// он может не успеть дойти до следующего валидатора.
const MIN_SLOT_TIME_LEFT_MS: u64 = 1000;

pub struct Node {
    name: String,
    port: u16,
    config: Arc<ChainConfig>,
    inner: Mutex<Inner>,
    students: Mutex<Students>,
    lessons: Mutex<Lessons>,
    issued: Mutex<BTreeSet<String>>,
    parking: Mutex<ParkingTickets>,
    storage: Storage,
    validator: Option<KeyPair>,
    cabinets: Vec<Arc<Cabinet>>,
    remote_cabinets: bool,
    /// Сессия браузера → кабинеты, в которые в ней вошли. После перезапуска
    /// узла вход нужен заново.
    sessions: Mutex<HashMap<String, BTreeSet<String>>>,
    corrections: Mutex<Vec<CorrectionRequest>>,
    private: Mutex<PrivateCases>,
    elections: Mutex<Vec<ElectionKey>>,
    secret: String,
    peers: Vec<Peer>,
    client: reqwest::Client,
    public_url: Option<String>,
}

/// Цепочка и очередь меняются вместе, поэтому под одной блокировкой.
struct Inner {
    chain: Blockchain,
    mempool: Vec<Transaction>,
}

/// Сосед и очередь сообщений к нему. Сообщения уходят строго по порядку,
/// иначе покупка с nonce 2 могла бы обогнать покупку с nonce 1.
struct Peer {
    url: String,
    outbox: mpsc::UnboundedSender<(&'static str, Vec<u8>)>,
}

enum Received {
    Accepted,
    Known,
    /// Блок с другой ветки, которая не длиннее нашей.
    Stale,
    /// Блок не стыкуется с вершиной: нужна синхронизация.
    NeedSync,
    Invalid(String),
}

pub async fn run(config: NodeConfig) -> anyhow::Result<()> {
    let chain_config = Arc::new(ChainConfig::load(&config.genesis, &config.shop)?);
    let validator = config.validator_key.as_deref().map(KeyPair::load).transpose()?;
    let mut cabinets: Vec<Arc<Cabinet>> = Vec::new();
    for c in &config.cabinets {
        if cabinets.iter().any(|x| x.login == c.login) {
            bail!("кабинет «{}» описан в node.toml дважды", c.login);
        }
        cabinets.push(Arc::new(Cabinet::load(c, &chain_config)?));
    }
    if let Some(v) = &validator
        && chain_config.validator(&v.public_key()).is_none()
    {
        bail!("ключа валидатора «{}» нет в genesis.json", v.name());
    }
    let name = match &validator {
        Some(v) => v.name().to_owned(),
        None => format!("узел :{}", config.port),
    };

    let storage = Storage::new(&config.data_dir);
    let chain = match storage.load_chain(chain_config.clone(), unix_now()) {
        Ok(chain) => chain,
        Err(e) => {
            // Испорченную цепочку не чиним и не удаляем: откладываем в сторону
            // и забираем правильную у соседей.
            let moved = storage.set_aside_chain()?;
            println!("[{name}] {e:#}");
            println!(
                "[{name}] испорченная цепочка сохранена в {}, начинаю с genesis и забираю цепочку у соседей",
                moved.display()
            );
            Blockchain::new(chain_config.clone())
        }
    };
    storage.save_chain(&chain)?;

    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(1))
        .timeout(Duration::from_secs(5))
        .build()?;
    let mut workers = Vec::new();
    let peers = config
        .peers
        .iter()
        .filter_map(|p| normalize_peer(p))
        .map(|url| {
            let (outbox, rx) = mpsc::unbounded_channel();
            workers.push((url.clone(), rx));
            Peer { url, outbox }
        })
        .collect();

    let node = Arc::new(Node {
        name,
        port: config.port,
        config: chain_config,
        inner: Mutex::new(Inner {
            chain,
            mempool: Vec::new(),
        }),
        students: Mutex::new(storage.load_students()?),
        lessons: Mutex::new(Lessons::default()),
        issued: Mutex::new(storage.load_issued()?),
        parking: Mutex::new(storage.load_parking()?),
        corrections: Mutex::new(storage.load_corrections()?),
        private: Mutex::new(storage.load_private()?),
        elections: Mutex::new(storage.load_elections()?),
        secret: storage.load_secret()?,
        storage,
        validator,
        cabinets,
        remote_cabinets: config.remote_cabinets,
        sessions: Mutex::new(HashMap::new()),
        peers,
        client,
        public_url: config.public_url,
    });
    for (url, rx) in workers {
        tokio::spawn(peer_worker(node.clone(), url, rx));
    }

    let listener = TcpListener::bind((config.bind.as_str(), config.port))
        .await
        .with_context(|| format!("не удалось занять порт {}", config.port))?;
    node.log(format!(
        "узел запущен на http://{}:{}, блоков: {}, соседи: {}",
        config.bind,
        config.port,
        node.lock().chain.blocks().len(),
        if node.peers.is_empty() {
            "нет".to_owned()
        } else {
            node.peers.iter().map(|p| p.url.as_str()).collect::<Vec<_>>().join(", ")
        }
    ));
    if !node.cabinets.is_empty() {
        node.log(format!("кабинеты: http://127.0.0.1:{}/admin", config.port));
    }
    if node.cabinet_with("election").is_some() {
        tokio::spawn(elections::ballot_loop(node.clone()));
    }

    // Сначала догоняем соседей, потом начинаем выпускать блоки:
    // иначе вернувшийся узел собрал бы блок поверх устаревшей вершины.
    let startup = node.clone();
    tokio::spawn(async move {
        startup.sync_with_peers(true).await;
        if startup.validator.is_some() {
            tokio::spawn(slot_loop(startup.clone()));
        }
        loop {
            tokio::time::sleep(SYNC_INTERVAL).await;
            startup.sync_with_peers(false).await;
        }
    });

    let admin = admin::routes()
        .merge(parking::admin_routes())
        .merge(records::admin_routes())
        .merge(academic::admin_routes())
        .merge(stats::admin_routes())
        .merge(cabinet::admin_routes())
        .merge(cases::admin_routes())
        .merge(finance::admin_routes())
        .route_layer(middleware::from_fn_with_state(node.clone(), cabinet::auth));
    let app = Router::new()
        .merge(web::routes())
        .merge(api::routes())
        .merge(parking::routes())
        .merge(records::routes())
        .merge(academic::routes())
        .merge(cabinet::routes())
        .merge(cases::routes())
        .merge(documents::routes())
        .merge(finance::routes())
        .merge(admin)
        .route("/p2p/tx", post(p2p_tx))
        .route("/p2p/block", post(p2p_block))
        .route("/p2p/chain", get(p2p_chain))
        .layer(middleware::map_response(json_charset))
        .with_state(node);
    axum::serve(listener, app).await?;
    Ok(())
}

async fn p2p_tx(State(node): State<Arc<Node>>, Json(tx): Json<Transaction>) -> (StatusCode, String) {
    match node.submit_tx(tx) {
        Ok(true) => (StatusCode::OK, "транзакция принята".into()),
        Ok(false) => (StatusCode::OK, "транзакция уже есть".into()),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()),
    }
}

async fn p2p_chain(State(node): State<Arc<Node>>) -> Json<Vec<Block>> {
    Json(node.lock().chain.blocks().to_vec())
}

async fn p2p_block(State(node): State<Arc<Node>>, Json(block): Json<Block>) -> (StatusCode, String) {
    let index = block.index;
    let from = node.validator_name(&block.validator);
    match node.receive_block(block.clone()) {
        Received::Accepted => {
            node.log(format!(
                "принят блок #{index} от «{from}» (слот {}), транзакций: {}",
                block.slot,
                block.transactions.len()
            ));
            node.broadcast("/p2p/block", &block);
            (StatusCode::OK, "блок принят".into())
        }
        Received::Known => (StatusCode::OK, "блок уже есть".into()),
        Received::Stale => (StatusCode::CONFLICT, "блок с ветки, которая не длиннее нашей".into()),
        Received::NeedSync => {
            node.log(format!("блок #{index} не стыкуется с цепочкой, синхронизируюсь"));
            let n = node.clone();
            tokio::spawn(async move { n.sync_with_peers(true).await });
            (StatusCode::ACCEPTED, "блок не стыкуется, запущена синхронизация".into())
        }
        Received::Invalid(reason) => {
            node.log(format!("отклонён блок #{index} от «{from}»: {reason}"));
            (StatusCode::BAD_REQUEST, reason)
        }
    }
}

impl Node {
    fn log(&self, message: impl Display) {
        println!("[{}] {message}", self.name);
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn students(&self) -> MutexGuard<'_, Students> {
        self.students.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn lessons(&self) -> MutexGuard<'_, Lessons> {
        self.lessons.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn issued(&self) -> MutexGuard<'_, BTreeSet<String>> {
        self.issued.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn parking_tickets(&self) -> MutexGuard<'_, ParkingTickets> {
        self.parking.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn correction_requests(&self) -> MutexGuard<'_, Vec<CorrectionRequest>> {
        self.corrections.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn private(&self) -> MutexGuard<'_, PrivateCases> {
        self.private.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn elections(&self) -> MutexGuard<'_, Vec<ElectionKey>> {
        self.elections.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn sessions(&self) -> MutexGuard<'_, HashMap<String, BTreeSet<String>>> {
        self.sessions.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Состояние с учётом очереди: что увидит следующий блок.
    fn pending_state(&self) -> ChainState {
        self.states().1
    }

    /// Состояние подтверждённой цепочки и оно же с учётом очереди.
    fn states(&self) -> (ChainState, ChainState) {
        let inner = self.lock();
        (inner.chain.state().clone(), inner.chain.pending_state(&inner.mempool))
    }

    fn validator_name(&self, key: &str) -> String {
        self.config
            .validator(key)
            .map_or_else(|| crate::short(key), |m| m.name.clone())
    }

    /// Проверяет транзакцию относительно цепочки и очереди, ставит в очередь
    /// и рассылает соседям. `Ok(false)` — такая транзакция уже в очереди.
    fn submit_tx(&self, tx: Transaction) -> Result<bool, TxError> {
        {
            let mut inner = self.lock();
            let id = tx.id();
            if inner.mempool.iter().any(|t| t.id() == id) {
                return Ok(false);
            }
            let pending = inner.chain.pending_state(&inner.mempool);
            validate_tx(&tx, &pending, &self.config)?;
            inner.mempool.push(tx.clone());
        }
        self.broadcast("/p2p/tx", &tx);
        Ok(true)
    }

    fn receive_block(&self, block: Block) -> Received {
        let mut inner = self.lock();
        let (tip_index, tip_hash) = (inner.chain.tip().index, inner.chain.tip().hash.clone());

        if block.index <= tip_index {
            let known = inner
                .chain
                .blocks()
                .get(block.index as usize)
                .is_some_and(|b| b.hash == block.hash);
            return if known { Received::Known } else { Received::Stale };
        }
        // Дешёвая проверка до любых действий: блок без подписи валидатора
        // не повод даже идти к соседям за цепочкой.
        if block.hash != block.calculate_hash()
            || self.config.validator(&block.validator).is_none()
            || !block.signature_is_valid()
        {
            return Received::Invalid("неверный хеш, подпись или валидатор не из списка".into());
        }
        if block.index != tip_index + 1 || block.prev_hash != tip_hash {
            return Received::NeedSync;
        }
        match inner.chain.add_block(block, unix_now()) {
            Ok(()) => {
                self.on_chain_changed(&mut inner);
                Received::Accepted
            }
            Err(e) => Received::Invalid(e.to_string()),
        }
    }

    /// Вызывается под блокировкой после любого изменения цепочки:
    /// сохраняет её и убирает из очереди то, что уже в блоках
    /// или больше не проходит проверку.
    fn on_chain_changed(&self, inner: &mut Inner) {
        if let Err(e) = self.storage.save_chain(&inner.chain) {
            self.log(format!("не удалось сохранить цепочку: {e:#}"));
        }
        let queue = std::mem::take(&mut inner.mempool);
        inner.mempool = inner.chain.split_queue(queue).0;
    }

    fn broadcast<T: serde::Serialize>(&self, path: &'static str, item: &T) {
        let Ok(body) = serde_json::to_vec(item) else {
            return;
        };
        for peer in &self.peers {
            let _ = peer.outbox.send((path, body.clone()));
        }
    }

    async fn sync_with_peers(&self, verbose: bool) {
        for peer in &self.peers {
            let response = match self.client.get(format!("{}/p2p/chain", peer.url)).send().await {
                Ok(r) => r,
                Err(_) => {
                    if verbose {
                        self.log(format!("сосед {} недоступен", peer.url));
                    }
                    continue;
                }
            };
            match response.json::<Vec<Block>>().await {
                Ok(blocks) => self.adopt_if_longer(&peer.url, blocks),
                Err(e) => self.log(format!("сосед {} прислал непонятный ответ: {e}", peer.url)),
            }
        }
    }

    fn adopt_if_longer(&self, peer: &str, blocks: Vec<Block>) {
        let mut inner = self.lock();
        let len = blocks.len();
        match inner.chain.replace_if_longer(blocks, unix_now()) {
            Ok(Some(orphaned)) => {
                self.log(format!("взята более длинная цепочка у {peer}: {len} блоков"));
                if !orphaned.is_empty() {
                    self.log(format!("в очередь возвращено транзакций из проигравшей ветки: {}", orphaned.len()));
                }
                let mut queue = orphaned;
                queue.append(&mut inner.mempool);
                inner.mempool = queue;
                self.on_chain_changed(&mut inner);
            }
            Ok(None) => {}
            Err(e) => self.log(format!("цепочка от {peer} отклонена: {e}")),
        }
    }

    /// Блокчейн сам не просыпается: когда в каком-то деле наступил срок,
    /// валидатор сообщает об этом сети транзакцией `RunDeadline`.
    fn submit_due_deadlines(&self, key: &KeyPair, now: u64) {
        if self.lock().chain.state().due_cases(now).is_empty() {
            return;
        }
        for (case, deadline) in self.pending_state().due_cases(now) {
            let tx = Transaction::signed(TxPayload::RunDeadline { case: case.clone(), deadline }, key);
            match self.submit_tx(tx) {
                Ok(_) => self.log(format!("наступил срок в деле {case}")),
                Err(e) => self.log(format!("срок в деле {case} не сработал: {e}")),
            }
        }
    }

    /// В свой слот собирает блок из очереди и добавляет его в цепочку.
    fn produce_block(&self, key: &KeyPair, slot: u64, now: u64) -> Option<Block> {
        let mut inner = self.lock();
        if inner.mempool.is_empty() || inner.chain.tip().slot >= slot {
            return None;
        }
        let Some(block) = inner.chain.build_block(key, slot, now, inner.mempool.clone()) else {
            // Все транзакции в очереди стали некорректными — выбрасываем их.
            self.on_chain_changed(&mut inner);
            return None;
        };
        if let Err(e) = inner.chain.add_block(block.clone(), now) {
            self.log(format!("собранный блок не прошёл проверку: {e}"));
            return None;
        }
        self.on_chain_changed(&mut inner);
        Some(block)
    }
}

/// Таймер слотов: время делится на слоты, валидаторы ходят по очереди.
/// В свой слот узел собирает блок, если в очереди есть транзакции.
async fn slot_loop(node: Arc<Node>) {
    let key = node.validator.as_ref().expect("slot_loop запускается только у валидатора");
    let me = key.public_key();
    node.log("валидатор: выпускаю блоки в свои слоты");
    let mut tick = tokio::time::interval(Duration::from_millis(250));
    loop {
        tick.tick().await;
        let now_ms = unix_now_ms();
        let now = now_ms / 1000;
        let Some(slot) = node.config.slot_at(now) else {
            continue;
        };
        if node.config.validator_for(slot).public_key != me {
            continue;
        }
        let slot_end_ms = node.config.slot_start(slot + 1) * 1000;
        if slot_end_ms.saturating_sub(now_ms) < MIN_SLOT_TIME_LEFT_MS {
            continue;
        }
        node.submit_due_deadlines(key, now);
        if let Some(block) = node.produce_block(key, slot, now) {
            node.log(format!(
                "выпущен блок #{} (слот {slot}), транзакций: {}",
                block.index,
                block.transactions.len()
            ));
            node.broadcast("/p2p/block", &block);
        }
    }
}

/// Отправляет сообщения соседу по порядку. О том, что сосед пропал или
/// вернулся, пишет в лог один раз, а не на каждое сообщение.
async fn peer_worker(node: Arc<Node>, url: String, mut rx: mpsc::UnboundedReceiver<(&'static str, Vec<u8>)>) {
    let mut up = true;
    while let Some((path, body)) = rx.recv().await {
        let result = node
            .client
            .post(format!("{url}{path}"))
            .header("content-type", "application/json")
            .body(body)
            .send()
            .await;
        match (result.is_ok(), up) {
            (false, true) => node.log(format!("сосед {url} недоступен")),
            (true, false) => node.log(format!("сосед {url} снова на связи")),
            _ => {}
        }
        up = result.is_ok();
    }
}

/// Явно указывает кодировку JSON. Без неё `Invoke-RestMethod`
/// в Windows PowerShell 5.1 читает ответ как Latin-1 и портит кириллицу.
async fn json_charset(mut response: axum::response::Response) -> axum::response::Response {
    use axum::http::{HeaderValue, header};
    if response.headers().get(header::CONTENT_TYPE).is_some_and(|v| v == "application/json") {
        response
            .headers_mut()
            .insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json; charset=utf-8"));
    }
    response
}

fn normalize_peer(peer: &str) -> Option<String> {
    let peer = peer.trim().trim_end_matches('/');
    if peer.is_empty() {
        None
    } else if peer.starts_with("http://") || peer.starts_with("https://") {
        Some(peer.to_owned())
    } else {
        Some(format!("http://{peer}"))
    }
}
