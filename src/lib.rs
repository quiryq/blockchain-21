//! Учебный блокчейн: цепочка блоков с Proof of Work и подписанные переводы
//! монет между кошельками.
//!
//! Модули:
//! - [`block`] — блок, хеш и перебор nonce;
//! - [`transaction`] — перевод, подпись и её проверка;
//! - [`wallet`] — ключи Ed25519 и адреса;
//! - [`validation`] — правила проверки транзакций, блоков и цепочки;
//! - [`chain`] — цепочка, балансы и майнинг;
//! - [`storage`] — `chain.json` и очередь переводов `mempool.json`;
//! - [`node`] — HTTP-узел и синхронизация с соседями.

pub mod block;
pub mod chain;
pub mod node;
pub mod storage;
pub mod transaction;
pub mod validation;
pub mod wallet;

/// Сколько нулей (hex-символов) должно быть в начале хеша блока.
/// Подобрано так, чтобы блок находился за несколько секунд.
pub const DIFFICULTY: usize = 6;

/// Награда майнеру за блок (coinbase-транзакция).
pub const MINING_REWARD: u64 = 50;
