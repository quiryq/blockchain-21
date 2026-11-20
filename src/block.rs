//! Блок и Proof of Work.

use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::transaction::Transaction;

/// Время genesis-блока (2026-11-18 00:00 UTC). Оно зафиксировано, чтобы
/// genesis у всех узлов получался одинаковым.
const GENESIS_TIMESTAMP: u64 = 1_794_960_000;

/// Через сколько попыток майнер проверяет, не пора ли остановиться.
const STOP_CHECK_INTERVAL: u64 = 1 << 14;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Block {
    pub index: u64,
    /// Время создания блока, секунды Unix.
    pub timestamp: u64,
    pub prev_hash: String,
    pub transactions: Vec<Transaction>,
    pub nonce: u64,
    /// SHA-256 от всех остальных полей, в hex.
    pub hash: String,
}

impl Block {
    /// Первый блок цепочки. Он одинаковый у всех и не требует PoW.
    pub fn genesis() -> Self {
        let mut block = Block {
            index: 0,
            timestamp: GENESIS_TIMESTAMP,
            prev_hash: "0".repeat(64),
            transactions: Vec::new(),
            nonce: 0,
            hash: String::new(),
        };
        block.hash = block.calculate_hash();
        block
    }

    /// SHA-256 от всех полей блока, кроме `hash`.
    pub fn calculate_hash(&self) -> String {
        let mut hasher =
            header_hasher(self.index, self.timestamp, &self.prev_hash, &self.transactions);
        hasher.update(self.nonce.to_le_bytes());
        hex::encode(hasher.finalize())
    }

    /// Перебирает `nonce`, пока хеш не начнётся с `difficulty` нулей.
    ///
    /// `should_stop` периодически опрашивается: если он вернул `true`
    /// (например, сосед уже прислал блок с этим номером), майнинг
    /// прерывается и функция возвращает `None`.
    pub fn mine(
        index: u64,
        prev_hash: String,
        transactions: Vec<Transaction>,
        difficulty: usize,
        should_stop: impl Fn() -> bool,
    ) -> Option<Block> {
        assert!(difficulty <= 64, "в SHA-256 всего 64 hex-символа");
        let timestamp = unix_now();
        // Всё, кроме nonce, хешируем один раз, а потом только клонируем
        // состояние хешера: так перебор идёт в разы быстрее.
        let header = header_hasher(index, timestamp, &prev_hash, &transactions);

        let mut nonce: u64 = 0;
        loop {
            if nonce % STOP_CHECK_INTERVAL == 0 && should_stop() {
                return None;
            }
            let mut hasher = header.clone();
            hasher.update(nonce.to_le_bytes());
            let digest = hasher.finalize();
            if digest_meets_difficulty(&digest, difficulty) {
                return Some(Block {
                    index,
                    timestamp,
                    prev_hash,
                    transactions,
                    nonce,
                    hash: hex::encode(digest),
                });
            }
            nonce = nonce.wrapping_add(1);
        }
    }
}

/// Начинается ли hex-хеш с `difficulty` нулей.
pub fn hash_meets_difficulty(hash: &str, difficulty: usize) -> bool {
    hash.len() >= difficulty && hash.as_bytes()[..difficulty].iter().all(|&c| c == b'0')
}

/// То же, что [`hash_meets_difficulty`], но по сырым байтам: один байт — два hex-символа.
fn digest_meets_difficulty(digest: &[u8], difficulty: usize) -> bool {
    let full_bytes = difficulty / 2;
    digest[..full_bytes].iter().all(|&b| b == 0)
        && (difficulty % 2 == 0 || digest[full_bytes] >> 4 == 0)
}

/// Хешер, в который уже записаны все поля блока, кроме `nonce` и `hash`.
/// Перед полями переменной длины пишем их длину, чтобы разные блоки
/// не могли дать одинаковый поток байт.
fn header_hasher(index: u64, timestamp: u64, prev_hash: &str, txs: &[Transaction]) -> Sha256 {
    let tx_bytes = serde_json::to_vec(txs).expect("транзакции всегда сериализуются в JSON");
    let mut hasher = Sha256::new();
    hasher.update(index.to_le_bytes());
    hasher.update(timestamp.to_le_bytes());
    hasher.update((prev_hash.len() as u64).to_le_bytes());
    hasher.update(prev_hash.as_bytes());
    hasher.update((tx_bytes.len() as u64).to_le_bytes());
    hasher.update(&tx_bytes);
    hasher
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn genesis_is_deterministic() {
        assert_eq!(Block::genesis(), Block::genesis());
        assert_eq!(Block::genesis().hash, Block::genesis().calculate_hash());
    }

    #[test]
    fn mined_block_meets_difficulty() {
        let block = Block::mine(1, "ab".into(), Vec::new(), 3, || false).unwrap();
        assert!(hash_meets_difficulty(&block.hash, 3));
        assert_eq!(block.hash, block.calculate_hash());
    }

    #[test]
    fn digest_check_matches_hex_check() {
        let cases: [&[u8]; 4] = [&[0x00, 0x0f, 0xff], &[0x00, 0x00, 0x10], &[0x01, 0, 0], &[0, 0, 0]];
        for digest in cases {
            let hex = hex::encode(digest);
            for difficulty in 0..=6 {
                assert_eq!(
                    digest_meets_difficulty(digest, difficulty),
                    hash_meets_difficulty(&hex, difficulty),
                    "{hex} / {difficulty}"
                );
            }
        }
    }

    #[test]
    fn mining_can_be_stopped() {
        assert!(Block::mine(1, "ab".into(), Vec::new(), 64, || true).is_none());
    }
}
