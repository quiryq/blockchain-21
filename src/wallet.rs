//! Кошелёк: пара ключей Ed25519. Адрес — публичный ключ в hex.

use std::fs;
use std::path::Path;

use anyhow::{Context, bail};
use ed25519_dalek::{SigningKey, VerifyingKey};
use rand::rngs::OsRng;
use serde::{Deserialize, Serialize};

use crate::transaction::Transaction;

pub struct Wallet {
    key: SigningKey,
}

/// Формат файла кошелька. Секретный ключ хранится открытым текстом:
/// проект учебный, шифрования файла нет.
#[derive(Serialize, Deserialize)]
struct WalletFile {
    address: String,
    secret_key: String,
}

impl Wallet {
    pub fn generate() -> Self {
        Wallet {
            key: SigningKey::generate(&mut OsRng),
        }
    }

    pub fn address(&self) -> String {
        hex::encode(self.key.verifying_key().to_bytes())
    }

    pub fn signing_key(&self) -> &SigningKey {
        &self.key
    }

    /// Готовый подписанный перевод с этого кошелька.
    pub fn transfer(&self, to: &str, amount: u64, nonce: u64) -> Transaction {
        let mut tx = Transaction::new(&self.address(), to, amount, nonce);
        tx.sign(&self.key);
        tx
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            fs::create_dir_all(dir)
                .with_context(|| format!("не удалось создать каталог {}", dir.display()))?;
        }
        let file = WalletFile {
            address: self.address(),
            secret_key: hex::encode(self.key.to_bytes()),
        };
        fs::write(path, serde_json::to_string_pretty(&file)?)
            .with_context(|| format!("не удалось записать {}", path.display()))
    }

    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let text = fs::read_to_string(path).with_context(|| {
            format!(
                "не удалось прочитать кошелёк {} (создайте его командой `wallet new`)",
                path.display()
            )
        })?;
        let file: WalletFile = serde_json::from_str(&text)
            .with_context(|| format!("{} — не файл кошелька", path.display()))?;
        let secret: [u8; 32] = hex::decode(&file.secret_key)
            .ok()
            .and_then(|b| b.try_into().ok())
            .with_context(|| format!("в {} испорчен секретный ключ", path.display()))?;
        let wallet = Wallet {
            key: SigningKey::from_bytes(&secret),
        };
        if wallet.address() != file.address {
            bail!("в {} адрес не соответствует секретному ключу", path.display());
        }
        Ok(wallet)
    }
}

/// Разбирает адрес в публичный ключ. Принимается только каноническая
/// запись: 64 hex-символа в нижнем регистре. Иначе у одного ключа было бы
/// несколько адресов и баланс расползался бы по разным записям.
pub fn parse_address(address: &str) -> Option<VerifyingKey> {
    let bytes: [u8; 32] = hex::decode(address).ok()?.try_into().ok()?;
    if hex::encode(bytes) != address {
        return None;
    }
    VerifyingKey::from_bytes(&bytes).ok()
}

pub fn is_valid_address(address: &str) -> bool {
    parse_address(address).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_and_load_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("w.json");
        let wallet = Wallet::generate();
        wallet.save(&path).unwrap();
        let loaded = Wallet::load(&path).unwrap();
        assert_eq!(wallet.address(), loaded.address());
    }

    #[test]
    fn address_is_hex_public_key() {
        let address = Wallet::generate().address();
        assert_eq!(address.len(), 64);
        assert!(is_valid_address(&address));
        assert!(!is_valid_address(&address.to_uppercase()));
        assert!(!is_valid_address("not-an-address"));
    }
}
