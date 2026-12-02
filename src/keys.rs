//! Ключи Ed25519. Публичный ключ записывается как 64 hex-символа
//! в нижнем регистре — так его видят и узел, и браузер телефона.

use std::fs;
use std::path::Path;

use anyhow::{Context, bail};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use rand::rngs::OsRng;
use serde::{Deserialize, Serialize};

/// Ключ валидатора или преподавателя вместе с именем владельца.
/// Ключи студентов живут только в браузере телефона и сюда не попадают.
pub struct KeyPair {
    name: String,
    key: SigningKey,
}

/// Формат файла ключа. Секретный ключ хранится открытым текстом:
/// это демо, шифрования файла нет.
#[derive(Serialize, Deserialize)]
struct KeyFile {
    name: String,
    public_key: String,
    secret_key: String,
}

impl KeyPair {
    pub fn generate(name: &str) -> Self {
        KeyPair {
            name: name.to_owned(),
            key: SigningKey::generate(&mut OsRng),
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn public_key(&self) -> String {
        hex::encode(self.key.verifying_key().to_bytes())
    }

    /// Подпись Ed25519 в hex.
    pub fn sign(&self, message: &[u8]) -> String {
        hex::encode(self.key.sign(message).to_bytes())
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            fs::create_dir_all(dir)
                .with_context(|| format!("не удалось создать каталог {}", dir.display()))?;
        }
        let file = KeyFile {
            name: self.name.clone(),
            public_key: self.public_key(),
            secret_key: hex::encode(self.key.to_bytes()),
        };
        fs::write(path, serde_json::to_string_pretty(&file)?)
            .with_context(|| format!("не удалось записать {}", path.display()))
    }

    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let text = fs::read_to_string(path)
            .with_context(|| format!("не удалось прочитать ключ {}", path.display()))?;
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        let file: KeyFile = serde_json::from_str(text)
            .with_context(|| format!("{} — не файл ключа", path.display()))?;
        let secret: [u8; 32] = hex::decode(&file.secret_key)
            .ok()
            .and_then(|b| b.try_into().ok())
            .with_context(|| format!("в {} испорчен секретный ключ", path.display()))?;
        let pair = KeyPair {
            name: file.name,
            key: SigningKey::from_bytes(&secret),
        };
        if pair.public_key() != file.public_key {
            bail!("в {} публичный ключ не соответствует секретному", path.display());
        }
        Ok(pair)
    }
}

/// Разбирает публичный ключ. Принимается только каноническая запись:
/// 64 hex-символа в нижнем регистре, иначе у одного студента было бы
/// несколько «имён» и баланс расползался бы по разным записям.
pub fn parse_public_key(key: &str) -> Option<VerifyingKey> {
    let bytes: [u8; 32] = hex::decode(key).ok()?.try_into().ok()?;
    if hex::encode(bytes) != key {
        return None;
    }
    VerifyingKey::from_bytes(&bytes).ok()
}

pub fn is_valid_public_key(key: &str) -> bool {
    parse_public_key(key).is_some()
}

/// Подпись `signature` (hex) сделана ключом `public_key` над `message`.
/// Используется `verify_strict`: она отвергает слабые ключи и
/// неканонические подписи, а обычные подписи WebCrypto проходят.
pub fn verify_signature(public_key: &str, message: &[u8], signature: &str) -> bool {
    let Some(key) = parse_public_key(public_key) else {
        return false;
    };
    let Some(bytes) = hex::decode(signature).ok().and_then(|b| <[u8; 64]>::try_from(b).ok()) else {
        return false;
    };
    key.verify_strict(message, &Signature::from_bytes(&bytes)).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_and_load_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("k.json");
        let key = KeyPair::generate("Деканат");
        key.save(&path).unwrap();
        let loaded = KeyPair::load(&path).unwrap();
        assert_eq!(loaded.public_key(), key.public_key());
        assert_eq!(loaded.name(), "Деканат");
    }

    #[test]
    fn sign_and_verify() {
        let key = KeyPair::generate("t");
        let sig = key.sign(b"hello");
        assert!(verify_signature(&key.public_key(), b"hello", &sig));
        assert!(!verify_signature(&key.public_key(), b"hello!", &sig));
        assert!(!verify_signature(&KeyPair::generate("x").public_key(), b"hello", &sig));
        assert!(!verify_signature(&key.public_key(), b"hello", "zz"));
    }

    #[test]
    fn only_canonical_keys_are_valid() {
        let key = KeyPair::generate("t").public_key();
        assert!(is_valid_public_key(&key));
        assert!(!is_valid_public_key(&key.to_uppercase()));
        assert!(!is_valid_public_key("not-a-key"));
    }
}
