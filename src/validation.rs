//! Правила проверки транзакций, блоков и цепочки целиком.

use std::collections::HashMap;

use thiserror::Error;

use crate::MINING_REWARD;
use crate::block::{Block, hash_meets_difficulty};
use crate::transaction::Transaction;
use crate::wallet::is_valid_address;

/// Состояние счёта: баланс и nonce последнего перевода.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Account {
    pub balance: u64,
    pub nonce: u64,
}

/// Адрес → состояние счёта. Нигде не хранится, а пересчитывается по цепочке.
pub type Balances = HashMap<String, Account>;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TxError {
    #[error("coinbase-транзакция допустима только первой в блоке")]
    UnexpectedCoinbase,
    #[error("сумма перевода должна быть больше нуля")]
    ZeroAmount,
    #[error("неверный адрес получателя")]
    InvalidRecipient,
    #[error("подпись недействительна")]
    InvalidSignature,
    #[error("неверный nonce: ожидался {expected}, получен {got}")]
    InvalidNonce { expected: u64, got: u64 },
    #[error("недостаточно средств: на счёте {balance}, нужно {amount}")]
    InsufficientFunds { balance: u64, amount: u64 },
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum BlockError {
    #[error("index {got} не стыкуется с предыдущим блоком (ожидался {expected})")]
    InvalidIndex { expected: u64, got: u64 },
    #[error("prev_hash не совпадает с хешем предыдущего блока")]
    InvalidPrevHash,
    #[error("hash посчитан неверно: записан {stored}, на самом деле {actual}")]
    InvalidHash { stored: String, actual: String },
    #[error("hash не удовлетворяет сложности: нужно {difficulty} нулей в начале")]
    InsufficientWork { difficulty: usize },
    #[error("первая транзакция блока должна быть coinbase")]
    MissingCoinbase,
    #[error("в блоке больше одной coinbase (лишняя на позиции {position})")]
    ExtraCoinbase { position: usize },
    #[error("награда в coinbase должна быть {expected}, а не {got}")]
    CoinbaseAmount { expected: u64, got: u64 },
    #[error("неверная coinbase: {0}")]
    CoinbaseMalformed(&'static str),
    #[error("транзакция #{position}: {error}")]
    InvalidTransaction { position: usize, error: TxError },
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ChainError {
    #[error("цепочка пуста")]
    Empty,
    #[error("блок #0 испорчен: он не совпадает с genesis-блоком")]
    InvalidGenesis,
    /// `position` — место блока в цепочке. Поле `index` самого блока
    /// могли подделать, поэтому на него не опираемся.
    #[error("блок #{position} испорчен: {error}")]
    InvalidBlock { position: usize, error: BlockError },
}

/// Проверяет обычный перевод относительно текущих балансов: подпись верна,
/// баланса хватает, `nonce` = прошлый + 1, сумма больше нуля.
pub fn validate_tx(tx: &Transaction, balances: &Balances) -> Result<(), TxError> {
    let Some(from) = &tx.from else {
        return Err(TxError::UnexpectedCoinbase);
    };
    if tx.amount == 0 {
        return Err(TxError::ZeroAmount);
    }
    if !is_valid_address(&tx.to) {
        return Err(TxError::InvalidRecipient);
    }
    if !tx.verify() {
        return Err(TxError::InvalidSignature);
    }
    let account = balances.get(from).copied().unwrap_or_default();
    let expected = account.nonce + 1;
    if tx.nonce != expected {
        return Err(TxError::InvalidNonce {
            expected,
            got: tx.nonce,
        });
    }
    if account.balance < tx.amount {
        return Err(TxError::InsufficientFunds {
            balance: account.balance,
            amount: tx.amount,
        });
    }
    Ok(())
}

/// Применяет уже проверенную транзакцию к балансам.
pub fn apply_tx(balances: &mut Balances, tx: &Transaction) {
    if let Some(from) = &tx.from {
        let sender = balances.entry(from.clone()).or_default();
        sender.balance = sender.balance.saturating_sub(tx.amount);
        sender.nonce = tx.nonce;
    }
    let recipient = balances.entry(tx.to.clone()).or_default();
    recipient.balance = recipient.balance.saturating_add(tx.amount);
}

/// Проверяет блок относительно предыдущего и возвращает балансы после него.
///
/// Блок `prev_hash` и `index` стыкуются с предыдущим, `hash` посчитан верно
/// и удовлетворяет сложности, coinbase ровно одна и стоит первой,
/// остальные транзакции проходят [`validate_tx`] по очереди.
pub fn validate_block(
    block: &Block,
    prev: &Block,
    balances: &Balances,
    difficulty: usize,
) -> Result<Balances, BlockError> {
    let expected_index = prev.index + 1;
    if block.index != expected_index {
        return Err(BlockError::InvalidIndex {
            expected: expected_index,
            got: block.index,
        });
    }
    if block.prev_hash != prev.hash {
        return Err(BlockError::InvalidPrevHash);
    }
    let actual = block.calculate_hash();
    if block.hash != actual {
        return Err(BlockError::InvalidHash {
            stored: block.hash.clone(),
            actual,
        });
    }
    if !hash_meets_difficulty(&block.hash, difficulty) {
        return Err(BlockError::InsufficientWork { difficulty });
    }

    let Some((coinbase, rest)) = block.transactions.split_first() else {
        return Err(BlockError::MissingCoinbase);
    };
    if !coinbase.is_coinbase() {
        return Err(BlockError::MissingCoinbase);
    }
    validate_coinbase(coinbase, block.index)?;
    if let Some(i) = rest.iter().position(Transaction::is_coinbase) {
        return Err(BlockError::ExtraCoinbase { position: i + 1 });
    }

    let mut state = balances.clone();
    apply_tx(&mut state, coinbase);
    for (i, tx) in rest.iter().enumerate() {
        validate_tx(tx, &state)
            .map_err(|error| BlockError::InvalidTransaction { position: i + 1, error })?;
        apply_tx(&mut state, tx);
    }
    Ok(state)
}

fn validate_coinbase(tx: &Transaction, block_index: u64) -> Result<(), BlockError> {
    if tx.amount != MINING_REWARD {
        return Err(BlockError::CoinbaseAmount {
            expected: MINING_REWARD,
            got: tx.amount,
        });
    }
    if tx.signature.is_some() {
        return Err(BlockError::CoinbaseMalformed("у coinbase не должно быть подписи"));
    }
    if tx.nonce != block_index {
        return Err(BlockError::CoinbaseMalformed("nonce coinbase должен равняться index блока"));
    }
    if !is_valid_address(&tx.to) {
        return Err(BlockError::CoinbaseMalformed("неверный адрес получателя награды"));
    }
    Ok(())
}

/// Проверяет всю цепочку от genesis и возвращает итоговые балансы.
pub fn validate_chain(blocks: &[Block], difficulty: usize) -> Result<Balances, ChainError> {
    let Some((genesis, rest)) = blocks.split_first() else {
        return Err(ChainError::Empty);
    };
    if *genesis != Block::genesis() {
        return Err(ChainError::InvalidGenesis);
    }
    let mut state = Balances::new();
    let mut prev = genesis;
    for (i, block) in rest.iter().enumerate() {
        state = validate_block(block, prev, &state, difficulty)
            .map_err(|error| ChainError::InvalidBlock { position: i + 1, error })?;
        prev = block;
    }
    Ok(state)
}
