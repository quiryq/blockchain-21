//! Цепочка блоков: состояние, сборка блока в свой слот и выбор
//! длиннейшей цепочки.

use std::collections::HashSet;
use std::sync::Arc;

use crate::block::Block;
use crate::config::ChainConfig;
use crate::keys::KeyPair;
use crate::state::State;
use crate::transaction::Transaction;
use crate::time::unix_now;
use crate::validation::{BlockError, ChainError, TxError, check_tx, validate_block, validate_chain};

/// Цепочка всегда непуста и корректна: начинается с genesis, а каждый блок
/// прошёл [`validate_block`]. Состояние после последнего блока хранится
/// рядом, чтобы не пересчитывать его на каждый запрос.
#[derive(Debug, Clone)]
pub struct Blockchain {
    blocks: Vec<Block>,
    state: State,
    config: Arc<ChainConfig>,
}

/// Результат разбора очереди: что ещё может попасть в блок, а что уже никогда.
pub type SplitQueue = (Vec<Transaction>, Vec<(Transaction, TxError)>);

impl Blockchain {
    /// Новая цепочка из одного genesis-блока.
    pub fn new(config: Arc<ChainConfig>) -> Self {
        Blockchain {
            blocks: vec![Block::genesis(&config)],
            state: State::genesis(&config),
            config,
        }
    }

    /// Цепочка из готовых блоков (например, прочитанных из файла).
    pub fn from_blocks(blocks: Vec<Block>, config: Arc<ChainConfig>, now: u64) -> Result<Self, ChainError> {
        let state = validate_chain(&blocks, &config, now)?;
        Ok(Blockchain { blocks, state, config })
    }

    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    pub fn tip(&self) -> &Block {
        self.blocks.last().expect("в цепочке всегда есть genesis")
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    pub fn config(&self) -> &ChainConfig {
        &self.config
    }

    /// Состояние с учётом очереди: что будет, если все корректные
    /// транзакции из неё попадут в следующий блок.
    pub fn pending_state(&self, queue: &[Transaction]) -> State {
        let mut state = self.state_at(unix_now());
        split_valid(&mut state, queue.to_vec(), &self.config);
        state
    }

    /// Состояние, в котором «сейчас» — `now` (но не раньше последнего блока):
    /// по этому времени контракты считают сроки.
    fn state_at(&self, now: u64) -> State {
        let mut state = self.state.clone();
        state.now = now.max(self.tip().timestamp);
        state
    }

    /// Делит очередь на транзакции, которые ещё могут попасть в блок,
    /// и те, что уже никогда не пройдут проверку (например, уже в цепочке).
    pub fn split_queue(&self, queue: Vec<Transaction>) -> SplitQueue {
        self.split_queue_at(queue, unix_now())
    }

    fn split_queue_at(&self, queue: Vec<Transaction>, now: u64) -> SplitQueue {
        let mut state = self.state_at(now);
        split_valid(&mut state, queue, &self.config)
    }

    /// Добавляет блок в конец цепочки, если он проходит проверку.
    pub fn add_block(&mut self, block: Block, now: u64) -> Result<(), BlockError> {
        self.state = validate_block(&block, self.tip(), &self.state, &self.config, now)?;
        self.blocks.push(block);
        Ok(())
    }

    /// Собирает и подписывает следующий блок из транзакций очереди, которые
    /// проходят проверку по порядку. `None`, если таких нет: пустые блоки
    /// не создаются. Блок в цепочку не добавляется.
    pub fn build_block(&self, key: &KeyPair, slot: u64, timestamp: u64, queue: Vec<Transaction>) -> Option<Block> {
        let (accepted, _) = self.split_queue_at(queue, timestamp);
        if accepted.is_empty() {
            return None;
        }
        let tip = self.tip();
        Some(Block::new_signed(tip.index + 1, slot, timestamp, tip.hash.clone(), accepted, key))
    }

    /// Заменяет цепочку на `blocks`, если она длиннее и проходит проверку.
    /// Возвращает транзакции из нашей проигравшей ветки, которых нет в новой
    /// цепочке: их нужно вернуть в очередь. `None` — замены не было.
    pub fn replace_if_longer(&mut self, blocks: Vec<Block>, now: u64) -> Result<Option<Vec<Transaction>>, ChainError> {
        if blocks.len() <= self.blocks.len() {
            return Ok(None);
        }
        let state = validate_chain(&blocks, &self.config, now)?;
        let common = self
            .blocks
            .iter()
            .zip(&blocks)
            .take_while(|(a, b)| a.hash == b.hash)
            .count();
        let kept: HashSet<String> = blocks[common..]
            .iter()
            .flat_map(|b| &b.transactions)
            .map(Transaction::id)
            .collect();
        let orphaned = self.blocks[common..]
            .iter()
            .flat_map(|b| b.transactions.iter().cloned())
            .filter(|tx| !kept.contains(&tx.id()))
            .collect();
        self.blocks = blocks;
        self.state = state;
        Ok(Some(orphaned))
    }
}

/// Проверяет транзакции по порядку, применяя корректные к `state`.
fn split_valid(state: &mut State, queue: Vec<Transaction>, config: &ChainConfig) -> SplitQueue {
    let mut accepted = Vec::new();
    let mut rejected = Vec::new();
    for tx in queue {
        match check_tx(&tx, state, config).and_then(|()| state.apply(&tx, config, None)) {
            Ok(()) => accepted.push(tx),
            Err(error) => rejected.push((tx, error)),
        }
    }
    (accepted, rejected)
}
