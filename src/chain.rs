//! Цепочка блоков: балансы, добавление блоков и майнинг.

use crate::block::Block;
use crate::transaction::Transaction;
use crate::validation::{
    Account, Balances, BlockError, ChainError, TxError, apply_tx, validate_block, validate_chain,
    validate_tx,
};

/// Цепочка всегда непуста и корректна: начинается с genesis, а каждый блок
/// прошёл [`validate_block`]. Сложность не хранится в файле, её задаёт код.
#[derive(Debug, Clone)]
pub struct Blockchain {
    blocks: Vec<Block>,
    difficulty: usize,
}

/// Заготовка блока: всё, кроме найденного nonce.
pub struct BlockTemplate {
    pub index: u64,
    pub prev_hash: String,
    /// Coinbase и прошедшие проверку переводы из очереди.
    pub transactions: Vec<Transaction>,
    /// Переводы из очереди, которые не прошли проверку.
    pub rejected: Vec<(Transaction, TxError)>,
}

pub struct MinedBlock {
    pub block: Block,
    pub rejected: Vec<(Transaction, TxError)>,
}

impl Blockchain {
    /// Новая цепочка из одного genesis-блока.
    pub fn new(difficulty: usize) -> Self {
        Blockchain {
            blocks: vec![Block::genesis()],
            difficulty,
        }
    }

    /// Цепочка из готовых блоков (например, прочитанных из файла).
    pub fn from_blocks(blocks: Vec<Block>, difficulty: usize) -> Result<Self, ChainError> {
        validate_chain(&blocks, difficulty)?;
        Ok(Blockchain { blocks, difficulty })
    }

    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    pub fn tip(&self) -> &Block {
        self.blocks.last().expect("в цепочке всегда есть genesis")
    }

    pub fn difficulty(&self) -> usize {
        self.difficulty
    }

    /// Балансы, пересчитанные проходом по всей цепочке.
    pub fn balances(&self) -> Balances {
        let mut balances = Balances::new();
        for tx in self.blocks.iter().flat_map(|b| &b.transactions) {
            apply_tx(&mut balances, tx);
        }
        balances
    }

    pub fn account(&self, address: &str) -> Account {
        self.balances().get(address).copied().unwrap_or_default()
    }

    /// Балансы с учётом очереди: что будет, если все корректные переводы
    /// из неё попадут в следующий блок.
    pub fn pending_state(&self, queue: &[Transaction]) -> Balances {
        let mut state = self.balances();
        split_valid(&mut state, queue.to_vec());
        state
    }

    /// Разделяет очередь на переводы, которые ещё могут попасть в блок,
    /// и те, что уже никогда не пройдут проверку.
    pub fn split_queue(&self, queue: Vec<Transaction>) -> (Vec<Transaction>, Vec<(Transaction, TxError)>) {
        let mut state = self.balances();
        split_valid(&mut state, queue)
    }

    /// Добавляет блок в конец цепочки, если он проходит проверку.
    pub fn add_block(&mut self, block: Block) -> Result<(), BlockError> {
        validate_block(&block, self.tip(), &self.balances(), self.difficulty)?;
        self.blocks.push(block);
        Ok(())
    }

    /// Собирает заготовку следующего блока: coinbase для `miner` и
    /// переводы из очереди, которые проходят проверку по порядку.
    pub fn build_template(&self, miner: &str, queue: Vec<Transaction>) -> BlockTemplate {
        let tip = self.tip();
        let index = tip.index + 1;
        let coinbase = Transaction::coinbase(miner, index);

        let mut state = self.balances();
        apply_tx(&mut state, &coinbase);
        let (accepted, rejected) = split_valid(&mut state, queue);

        let mut transactions = Vec::with_capacity(accepted.len() + 1);
        transactions.push(coinbase);
        transactions.extend(accepted);
        BlockTemplate {
            index,
            prev_hash: tip.hash.clone(),
            transactions,
            rejected,
        }
    }

    /// Берёт все транзакции из очереди, добавляет coinbase, перебирает nonce
    /// и дописывает найденный блок в цепочку. Очередь после вызова пуста:
    /// принятые переводы ушли в блок, отклонённые возвращаются в `rejected`.
    pub fn mine_block(&mut self, miner: &str, queue: &mut Vec<Transaction>) -> MinedBlock {
        let template = self.build_template(miner, std::mem::take(queue));
        let block = Block::mine(
            template.index,
            template.prev_hash,
            template.transactions,
            self.difficulty,
            || false,
        )
        .expect("без флага остановки майнинг всегда находит блок");
        self.add_block(block.clone())
            .expect("блок собран из проверенных транзакций и должен быть корректным");
        MinedBlock {
            block,
            rejected: template.rejected,
        }
    }

    /// Заменяет цепочку на `blocks`, если она длиннее и проходит проверку.
    /// Возвращает `true`, если замена произошла.
    pub fn replace_if_longer(&mut self, blocks: Vec<Block>) -> Result<bool, ChainError> {
        if blocks.len() <= self.blocks.len() {
            return Ok(false);
        }
        validate_chain(&blocks, self.difficulty)?;
        self.blocks = blocks;
        Ok(true)
    }
}

/// Проверяет переводы по порядку, применяя корректные к `state`.
fn split_valid(
    state: &mut Balances,
    queue: Vec<Transaction>,
) -> (Vec<Transaction>, Vec<(Transaction, TxError)>) {
    let mut accepted = Vec::new();
    let mut rejected = Vec::new();
    for tx in queue {
        match validate_tx(&tx, state) {
            Ok(()) => {
                apply_tx(state, &tx);
                accepted.push(tx);
            }
            Err(error) => rejected.push((tx, error)),
        }
    }
    (accepted, rejected)
}
