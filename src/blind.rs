//! Слепая подпись RSA (схема Чаума) для тайного голосования.
//!
//! 1. Телефон создаёт одноразовый ключ голосования и «ослепляет» его хеш
//!    случайным множителем: `m · r^e mod n`.
//! 2. Избирком проверяет, что просит студент с правом голоса, и подписывает
//!    ослеплённое число. Сам ключ он при этом не видит.
//! 3. Телефон снимает множитель и получает обычную подпись избиркома под
//!    своим одноразовым ключом — бюллетень.
//! 4. Голос подан с одноразового ключа: сеть видит подпись избиркома и знает,
//!    что голосует имеющий право, но не знает кто.
//!
//! Реализация учебная: для настоящих выборов нужен стандарт RFC 9474
//! и независимый аудит.

use rand::rngs::OsRng;
use rsa::traits::{PrivateKeyParts, PublicKeyParts};
use rsa::{BigUint, RsaPrivateKey};
use sha2::{Digest, Sha256};

/// Длина ключа избиркома.
pub const KEY_BITS: usize = 2048;
const E: u32 = 65_537;

/// Ключ избиркома для одних выборов: `n` публикуется, `d` остаётся у комиссии.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ElectionKey {
    pub n: String,
    d: String,
}

impl ElectionKey {
    pub fn generate() -> anyhow::Result<Self> {
        let key = RsaPrivateKey::new(&mut OsRng, KEY_BITS)?;
        Ok(ElectionKey {
            n: to_hex(key.n()),
            d: to_hex(key.d()),
        })
    }

    /// Подпись под ослеплённым числом. `None` — число вне диапазона.
    pub fn sign_blinded(&self, blinded: &str) -> Option<String> {
        let (n, d, b) = (parse(&self.n)?, parse(&self.d)?, parse(blinded)?);
        (b > BigUint::from(1u8) && b < n).then(|| to_hex(&b.modpow(&d, &n)))
    }
}

fn parse(s: &str) -> Option<BigUint> {
    if s.is_empty() || s.len() > KEY_BITS / 4 || !s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)) {
        return None;
    }
    BigUint::parse_bytes(s.as_bytes(), 16)
}

fn to_hex(v: &BigUint) -> String {
    v.to_str_radix(16)
}

/// Публичный ключ подходит: ровно нужная длина и нечётный модуль.
pub fn valid_modulus(n: &str) -> bool {
    parse(n).is_some_and(|v| v.bits() == KEY_BITS && &v % 2u8 == BigUint::from(1u8))
}

/// Сообщение бюллетеня → число: SHA-256 со счётчиком, растянутый на длину
/// ключа (минус байт, чтобы число точно было меньше модуля).
fn full_domain_hash(message: &str) -> BigUint {
    let mut out = Vec::new();
    for counter in 0u32.. {
        if out.len() >= KEY_BITS / 8 - 1 {
            break;
        }
        out.extend(Sha256::digest(format!("unicoin-ballot|{counter}|{message}").as_bytes()));
    }
    out.truncate(KEY_BITS / 8 - 1);
    BigUint::from_bytes_be(&out)
}

/// Что подписывает избирком: выборы и одноразовый ключ голосования.
pub fn ballot_message(case: &str, vote_key: &str) -> String {
    format!("{case}|{vote_key}")
}

/// Избирком честно подписал ослеплённое число: `sig^e = blinded (mod n)`.
pub fn blind_signature_ok(n: &str, blinded: &str, signature: &str) -> bool {
    let (Some(n), Some(b), Some(s)) = (parse(n), parse(blinded), parse(signature)) else {
        return false;
    };
    s < n && s.modpow(&BigUint::from(E), &n) == b
}

/// Бюллетень настоящий: подпись избиркома под одноразовым ключом.
pub fn credential_ok(n: &str, case: &str, vote_key: &str, credential: &str) -> bool {
    let (Some(n), Some(c)) = (parse(n), parse(credential)) else {
        return false;
    };
    c < n && c.modpow(&BigUint::from(E), &n) == full_domain_hash(&ballot_message(case, vote_key))
}

/// Действия телефона на Rust — для тестов (в браузере то же делает `web/ballot.js`).
pub mod voter {
    use super::*;
    use rand::RngCore;

    /// Ослепить ключ: возвращает `(blinded, r)`.
    pub fn blind(n: &str, case: &str, vote_key: &str) -> (String, String) {
        let n = parse(n).expect("модуль проверен");
        let mut bytes = vec![0u8; KEY_BITS / 8 - 1];
        OsRng.fill_bytes(&mut bytes);
        let r = BigUint::from_bytes_be(&bytes);
        let m = full_domain_hash(&ballot_message(case, vote_key));
        let b = m * r.modpow(&BigUint::from(E), &n) % &n;
        (to_hex(&b), to_hex(&r))
    }

    /// Снять множитель с подписи избиркома.
    pub fn unblind(n: &str, signature: &str, r: &str) -> String {
        let (n, s, r) = (parse(n).unwrap(), parse(signature).unwrap(), parse(r).unwrap());
        to_hex(&(s * mod_inverse(&r, &n) % &n))
    }

    /// Обратное по модулю расширенным алгоритмом Евклида.
    fn mod_inverse(a: &BigUint, n: &BigUint) -> BigUint {
        let zero = BigUint::from(0u8);
        let (mut t, mut new_t) = (zero.clone(), BigUint::from(1u8));
        let (mut r, mut new_r) = (n.clone(), a % n);
        while new_r != zero {
            let q = &r / &new_r;
            let next = (&t + n - (&q * &new_t) % n) % n;
            t = std::mem::replace(&mut new_t, next);
            let next = &r - &q * &new_r;
            r = std::mem::replace(&mut new_r, next);
        }
        t
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blind_signature_round_trip() {
        let key = ElectionKey::generate().unwrap();
        assert!(valid_modulus(&key.n));
        let (blinded, r) = voter::blind(&key.n, "c-1", "одноразовый");
        let sig = key.sign_blinded(&blinded).unwrap();
        assert!(blind_signature_ok(&key.n, &blinded, &sig));
        let credential = voter::unblind(&key.n, &sig, &r);
        assert!(credential_ok(&key.n, "c-1", "одноразовый", &credential));
        // Бюллетень не подходит к другому ключу, другим выборам и не подделывается.
        assert!(!credential_ok(&key.n, "c-1", "чужой", &credential));
        assert!(!credential_ok(&key.n, "c-2", "одноразовый", &credential));
        assert!(!credential_ok(&key.n, "c-1", "одноразовый", "ff"));
        // Избирком видел ослеплённое число, и оно не похоже на бюллетень.
        assert_ne!(sig, credential);
        assert!(!credential_ok(&key.n, "c-1", "одноразовый", &sig));
    }
}
