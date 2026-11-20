//! Перевод монет и его подпись.

use ed25519_dalek::{Signature, Signer, SigningKey};
use serde::{Deserialize, Serialize};

use crate::MINING_REWARD;
use crate::wallet::parse_address;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transaction {
    /// Адрес отправителя (публичный ключ в hex). `None` — coinbase-транзакция.
    pub from: Option<String>,
    /// Адрес получателя.
    pub to: String,
    pub amount: u64,
    /// Порядковый номер перевода отправителя: прошлый + 1.
    /// Защищает от повторной отправки той же транзакции.
    /// У coinbase здесь номер блока, чтобы награды не совпадали.
    pub nonce: u64,
    /// Подпись Ed25519 в hex. У coinbase её нет.
    pub signature: Option<String>,
}

impl Transaction {
    /// Неподписанный перевод. Подписать его нужно через [`Transaction::sign`].
    pub fn new(from: &str, to: &str, amount: u64, nonce: u64) -> Self {
        Transaction {
            from: Some(from.to_owned()),
            to: to.to_owned(),
            amount,
            nonce,
            signature: None,
        }
    }

    /// Награда майнеру за блок `block_index`.
    pub fn coinbase(to: &str, block_index: u64) -> Self {
        Transaction {
            from: None,
            to: to.to_owned(),
            amount: MINING_REWARD,
            nonce: block_index,
            signature: None,
        }
    }

    pub fn is_coinbase(&self) -> bool {
        self.from.is_none()
    }

    /// Подписывает перевод. Ключ должен соответствовать адресу `from`,
    /// иначе [`Transaction::verify`] вернёт `false`.
    pub fn sign(&mut self, key: &SigningKey) {
        let signature = key.sign(&self.signing_bytes());
        self.signature = Some(hex::encode(signature.to_bytes()));
    }

    /// Подпись есть и сделана ключом отправителя над текущими полями.
    pub fn verify(&self) -> bool {
        let (Some(from), Some(signature)) = (&self.from, &self.signature) else {
            return false;
        };
        let Some(public_key) = parse_address(from) else {
            return false;
        };
        let Some(bytes) = hex::decode(signature).ok().and_then(|b| <[u8; 64]>::try_from(b).ok())
        else {
            return false;
        };
        public_key
            .verify_strict(&self.signing_bytes(), &Signature::from_bytes(&bytes))
            .is_ok()
    }

    /// Байты, которые подписываются: все поля, кроме самой подписи.
    fn signing_bytes(&self) -> Vec<u8> {
        format!(
            "rust-blockchain-tx|{}|{}|{}|{}",
            self.from.as_deref().unwrap_or(""),
            self.to,
            self.amount,
            self.nonce
        )
        .into_bytes()
    }
}
