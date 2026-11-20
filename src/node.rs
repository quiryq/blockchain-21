//! Узел сети: HTTP API на `axum` и синхронизация с соседями.
//!
//! - `GET /chain` отдаёт цепочку целиком;
//! - `POST /block` принимает блок от соседа.
//!
//! Добытый или принятый блок рассылается всем соседям. При старте и при
//! блоке, который не стыкуется с нашей цепочкой, узел забирает `GET /chain`
//! у соседей и оставляет самую длинную из корректных цепочек.

use std::fmt::Display;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use anyhow::Context;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use tokio::net::TcpListener;
use tokio::runtime::Handle;

use crate::block::{Block, hash_meets_difficulty};
use crate::chain::Blockchain;
use crate::storage::Storage;

pub struct NodeConfig {
    pub port: u16,
    /// Адреса соседей: `127.0.0.1:3001` или `http://127.0.0.1:3001`.
    pub peers: Vec<String>,
    pub storage: Storage,
    /// Адрес для наград. `None` — узел не майнит, а только хранит и пересылает блоки.
    pub miner: Option<String>,
    pub difficulty: usize,
}

struct Node {
    port: u16,
    chain: Mutex<Blockchain>,
    /// Растёт при каждом изменении цепочки. По нему майнер понимает,
    /// что его заготовка устарела.
    version: AtomicU64,
    peers: Vec<String>,
    storage: Storage,
    client: reqwest::Client,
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
    let chain = config.storage.load_chain(config.difficulty)?;
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(1))
        .timeout(Duration::from_secs(5))
        .build()?;
    let node = Arc::new(Node {
        port: config.port,
        chain: Mutex::new(chain),
        version: AtomicU64::new(0),
        peers: config.peers.iter().filter_map(|p| normalize_peer(p)).collect(),
        storage: config.storage,
        client,
    });

    let listener = TcpListener::bind(("127.0.0.1", config.port))
        .await
        .with_context(|| format!("не удалось занять порт {}", config.port))?;
    node.log(format!(
        "узел запущен на http://127.0.0.1:{}, блоков: {}, соседи: {}",
        config.port,
        node.lock().blocks().len(),
        if node.peers.is_empty() { "нет".to_owned() } else { node.peers.join(", ") }
    ));

    // Сначала синхронизируемся, потом (если нужно) начинаем майнить.
    // Сервер в это время уже отвечает соседям.
    let startup = node.clone();
    let miner = config.miner;
    tokio::spawn(async move {
        startup.sync_with_peers().await;
        if let Some(miner) = miner {
            let handle = Handle::current();
            std::thread::spawn(move || mining_loop(startup, miner, handle));
        }
    });

    let app = Router::new()
        .route("/chain", get(get_chain))
        .route("/block", post(post_block))
        .with_state(node);
    axum::serve(listener, app).await?;
    Ok(())
}

async fn get_chain(State(node): State<Arc<Node>>) -> Json<Vec<Block>> {
    Json(node.lock().blocks().to_vec())
}

async fn post_block(State(node): State<Arc<Node>>, Json(block): Json<Block>) -> (StatusCode, String) {
    let index = block.index;
    match node.receive_block(block.clone()) {
        Received::Accepted => {
            node.log(format!("принят блок #{index} от соседа"));
            tokio::spawn(node.clone().broadcast(block));
            (StatusCode::OK, "блок принят".into())
        }
        Received::Known => (StatusCode::OK, "блок уже есть".into()),
        Received::Stale => (StatusCode::CONFLICT, "блок с ветки, которая не длиннее нашей".into()),
        Received::NeedSync => {
            node.log(format!("блок #{index} не стыкуется с цепочкой, синхронизируюсь"));
            let n = node.clone();
            tokio::spawn(async move { n.sync_with_peers().await });
            (StatusCode::ACCEPTED, "блок не стыкуется, запущена синхронизация".into())
        }
        Received::Invalid(reason) => {
            node.log(format!("отклонён блок #{index}: {reason}"));
            (StatusCode::BAD_REQUEST, reason)
        }
    }
}

impl Node {
    fn log(&self, message: impl Display) {
        println!("[{}] {message}", self.port);
    }

    fn lock(&self) -> MutexGuard<'_, Blockchain> {
        self.chain.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn receive_block(&self, block: Block) -> Received {
        let mut chain = self.lock();
        let (tip_index, tip_hash) = (chain.tip().index, chain.tip().hash.clone());

        if block.index <= tip_index {
            let known = chain
                .blocks()
                .get(block.index as usize)
                .is_some_and(|b| b.hash == block.hash);
            return if known { Received::Known } else { Received::Stale };
        }
        // Дешёвая проверка до любых действий: блок без PoW не повод
        // даже идти к соседям за цепочкой.
        if block.hash != block.calculate_hash() || !hash_meets_difficulty(&block.hash, chain.difficulty()) {
            return Received::Invalid("hash посчитан неверно или PoW не выполнен".into());
        }
        if block.index != tip_index + 1 || block.prev_hash != tip_hash {
            return Received::NeedSync;
        }
        match chain.add_block(block) {
            Ok(()) => {
                self.on_chain_changed(&chain);
                Received::Accepted
            }
            Err(e) => Received::Invalid(e.to_string()),
        }
    }

    /// Вызывается под блокировкой цепочки после любого её изменения.
    fn on_chain_changed(&self, chain: &Blockchain) {
        self.version.fetch_add(1, Ordering::SeqCst);
        if let Err(e) = self.storage.save_chain(chain) {
            self.log(format!("не удалось сохранить цепочку: {e:#}"));
        }
        // Убираем из очереди переводы, которые уже в цепочке или стали невозможны.
        if let Ok(queue) = self.storage.load_mempool() {
            let (still_valid, dropped) = chain.split_queue(queue);
            if !dropped.is_empty() {
                let _ = self.storage.save_mempool(&still_valid);
            }
        }
    }

    async fn broadcast(self: Arc<Self>, block: Block) {
        for peer in &self.peers {
            if let Err(e) = self.client.post(format!("{peer}/block")).json(&block).send().await {
                self.log(format!("не удалось отправить блок #{} узлу {peer}: {e}", block.index));
            }
        }
    }

    async fn sync_with_peers(&self) {
        for peer in &self.peers {
            let response = match self.client.get(format!("{peer}/chain")).send().await {
                Ok(r) => r,
                Err(_) => {
                    self.log(format!("сосед {peer} недоступен"));
                    continue;
                }
            };
            match response.json::<Vec<Block>>().await {
                Ok(blocks) => self.adopt_if_longer(peer, blocks),
                Err(e) => self.log(format!("сосед {peer} прислал непонятный ответ: {e}")),
            }
        }
    }

    fn adopt_if_longer(&self, peer: &str, blocks: Vec<Block>) {
        let mut chain = self.lock();
        let len = blocks.len();
        match chain.replace_if_longer(blocks) {
            Ok(true) => {
                self.log(format!("взята более длинная цепочка у {peer}: {len} блоков"));
                self.on_chain_changed(&chain);
            }
            Ok(false) => {}
            Err(e) => self.log(format!("цепочка от {peer} отклонена: {e}")),
        }
    }
}

/// Майнинг в отдельном потоке: он нагружает процессор и не должен мешать серверу.
fn mining_loop(node: Arc<Node>, miner: String, handle: Handle) {
    node.log("майнинг запущен");
    loop {
        let (template, version, difficulty) = {
            let chain = node.lock();
            let queue = node.storage.load_mempool().unwrap_or_else(|e| {
                node.log(format!("не удалось прочитать очередь: {e:#}"));
                Vec::new()
            });
            let version = node.version.load(Ordering::SeqCst);
            (chain.build_template(&miner, queue), version, chain.difficulty())
        };
        let index = template.index;
        let transfers = template.transactions.len() - 1;
        let started = Instant::now();

        let stale = || node.version.load(Ordering::SeqCst) != version;
        let Some(block) =
            Block::mine(index, template.prev_hash, template.transactions, difficulty, stale)
        else {
            continue; // цепочка изменилась — собираем заготовку заново
        };

        let accepted = {
            let mut chain = node.lock();
            if node.version.load(Ordering::SeqCst) != version {
                false
            } else {
                match chain.add_block(block.clone()) {
                    Ok(()) => {
                        node.on_chain_changed(&chain);
                        true
                    }
                    Err(e) => {
                        node.log(format!("добытый блок не прошёл проверку: {e}"));
                        false
                    }
                }
            }
        };
        if accepted {
            node.log(format!(
                "добыт блок #{index} за {:.1} с, переводов: {transfers}",
                started.elapsed().as_secs_f64()
            ));
            handle.spawn(node.clone().broadcast(block));
        }
    }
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
