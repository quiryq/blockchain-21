//! Блок Proof of Authority.
//!
//! Вместо перебора `nonce` блок подписывается ключом валидатора, чей сейчас
//! слот. Хеш считается из всех полей, кроме `hash` и `signature`,
//! а валидатор подписывает 32 байта этого хеша.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::config::ChainConfig;
use crate::keys::{KeyPair, verify_signature};
use crate::transaction::Transaction;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Block {
    pub index: u64,
    /// Время создания блока, секунды Unix. Должно попадать в слот `slot`.
    pub timestamp: u64,
    pub slot: u64,
    pub prev_hash: String,
    pub transactions: Vec<Transaction>,
    /// Публичный ключ валидатора, который собрал и подписал блок.
    pub validator: String,
    /// SHA-256 от всех полей, кроме `hash` и `signature`, в hex.
    pub hash: String,
    /// Подпись валидатора над хешем, hex.
    pub signature: String,
}

impl Block {
    /// Первый блок цепочки. Он строится из конфигурации и одинаков у всех
    /// узлов с одинаковыми `genesis.json` и `shop.json`: их хеш записан
    /// в `prev_hash`. Подписи у genesis нет.
    pub fn genesis(config: &ChainConfig) -> Self {
        let mut block = Block {
            index: 0,
            timestamp: config.genesis.network_start,
            slot: 0,
            prev_hash: config.hash().to_owned(),
            transactions: Vec::new(),
            validator: String::new(),
            hash: String::new(),
            signature: String::new(),
        };
        block.hash = block.calculate_hash();
        block
    }

    /// Собирает и подписывает блок.
    pub fn new_signed(
        index: u64,
        slot: u64,
        timestamp: u64,
        prev_hash: String,
        transactions: Vec<Transaction>,
        key: &KeyPair,
    ) -> Self {
        let mut block = Block {
            index,
            timestamp,
            slot,
            prev_hash,
            transactions,
            validator: key.public_key(),
            hash: String::new(),
            signature: String::new(),
        };
        block.hash = block.calculate_hash();
        block.signature = key.sign(&hash_bytes(&block.hash));
        block
    }

    /// SHA-256 от всех полей, кроме `hash` и `signature`. Перед полями
    /// переменной длины пишется их длина, чтобы разные блоки не могли
    /// дать одинаковый поток байт.
    pub fn calculate_hash(&self) -> String {
        let tx_bytes =
            serde_json::to_vec(&self.transactions).expect("транзакции всегда сериализуются в JSON");
        let mut h = Sha256::new();
        h.update(self.index.to_le_bytes());
        h.update(self.timestamp.to_le_bytes());
        h.update(self.slot.to_le_bytes());
        for field in [self.prev_hash.as_bytes(), &tx_bytes, self.validator.as_bytes()] {
            h.update((field.len() as u64).to_le_bytes());
            h.update(field);
        }
        hex::encode(h.finalize())
    }

    /// Подпись над `hash` сделана ключом `validator`.
    pub fn signature_is_valid(&self) -> bool {
        verify_signature(&self.validator, &hash_bytes(&self.hash), &self.signature)
    }
}

/// Хеш в виде байт. Если `hash` — не hex, получится пустой срез
/// и подпись просто не сойдётся.
fn hash_bytes(hash: &str) -> Vec<u8> {
    hex::decode(hash).unwrap_or_default()
}
