//! Транзакции UniCoin и их подпись.
//!
//! Типов четыре: `RegisterStudent`, `Attendance`, `Grade` (подписывает
//! преподаватель) и `Purchase` (подписывает студент). Типа `Transfer` нет
//! сознательно: монеты нельзя передать другому студенту, только заработать
//! и потратить в магазине.
//!
//! Подписываемые данные — не JSON, а строка фиксированного формата
//! (см. [`Transaction::signing_bytes`]). Так браузер телефона и узел на Rust
//! гарантированно подписывают и проверяют одни и те же байты.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::keys::{KeyPair, verify_signature};

/// Часть семестра, за которую ставится оценка.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum SemesterPart {
    Att1,
    Att2,
    Final,
}

impl SemesterPart {
    pub const ALL: [SemesterPart; 3] = [SemesterPart::Att1, SemesterPart::Att2, SemesterPart::Final];

    /// Максимум баллов: 30 + 30 + 40 = 100 за предмет.
    pub fn max_points(self) -> u32 {
        match self {
            SemesterPart::Att1 | SemesterPart::Att2 => 30,
            SemesterPart::Final => 40,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            SemesterPart::Att1 => "Att1",
            SemesterPart::Att2 => "Att2",
            SemesterPart::Final => "Final",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            SemesterPart::Att1 => "Аттестация 1",
            SemesterPart::Att2 => "Аттестация 2",
            SemesterPart::Final => "Финальный экзамен",
        }
    }
}

/// Как студент попал в список пары.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Mark {
    /// Студент сам отсканировал QR: подпись его ключом над
    /// [`checkin_message`] с кодом, который был на экране.
    Signed { code: String, signature: String },
    /// Преподаватель добавил студента вручную («без подписи студента»).
    Manual,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttendanceEntry {
    pub student: String,
    pub mark: Mark,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum TxPayload {
    /// Студент с этим ключом появляется в системе. Имя в цепочку не пишется.
    RegisterStudent { student: String },
    /// Закрытая пара: +2 монеты каждому из списка.
    Attendance {
        lesson_id: String,
        subject: String,
        /// Дата пары, `YYYY-MM-DD`.
        date: String,
        entries: Vec<AttendanceEntry>,
    },
    /// Оценка за часть семестра: +баллы монет.
    Grade {
        student: String,
        subject: String,
        part: SemesterPart,
        points: u32,
    },
    /// Покупка в магазине: монеты сжигаются. `nonce` — номер покупки
    /// студента (прошлый + 1), защищает от повторной отправки.
    Purchase { item: String, price: u64, nonce: u64 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transaction {
    pub payload: TxPayload,
    /// Публичный ключ того, кто подписал: преподавателя или студента (для покупки).
    pub signer: String,
    /// Подпись Ed25519 над [`Transaction::signing_bytes`], hex.
    pub signature: String,
}

impl Transaction {
    /// Транзакция, подписанная ключом с узла (ключ преподавателя).
    pub fn signed(payload: TxPayload, key: &KeyPair) -> Self {
        let signer = key.public_key();
        let signature = key.sign(&Self::signing_bytes(&payload, &signer));
        Transaction {
            payload,
            signer,
            signature,
        }
    }

    /// Байты, которые подписываются: все поля, кроме подписи, одной строкой.
    ///
    /// Все поля, кроме ключей и чисел, — идентификаторы из [`crate::config::is_valid_id`],
    /// коды из букв и цифр или даты: в них нет `|`, `:` и `,`, поэтому
    /// разные транзакции не могут дать одну и ту же строку.
    pub fn signing_bytes(payload: &TxPayload, signer: &str) -> Vec<u8> {
        let s = match payload {
            TxPayload::RegisterStudent { student } => {
                format!("unicoin|register|{student}|{signer}")
            }
            TxPayload::Attendance {
                lesson_id,
                subject,
                date,
                entries,
            } => {
                let list: Vec<String> = entries
                    .iter()
                    .map(|e| match &e.mark {
                        Mark::Signed { code, signature } => {
                            format!("{}:signed:{code}:{signature}", e.student)
                        }
                        Mark::Manual => format!("{}:manual", e.student),
                    })
                    .collect();
                format!(
                    "unicoin|attendance|{lesson_id}|{subject}|{date}|{}|{signer}",
                    list.join(",")
                )
            }
            TxPayload::Grade {
                student,
                subject,
                part,
                points,
            } => format!(
                "unicoin|grade|{student}|{subject}|{}|{points}|{signer}",
                part.as_str()
            ),
            TxPayload::Purchase { item, price, nonce } => purchase_message(item, *price, *nonce, signer),
        };
        s.into_bytes()
    }

    /// Подпись верна и сделана ключом `signer`.
    pub fn verify(&self) -> bool {
        verify_signature(
            &self.signer,
            &Self::signing_bytes(&self.payload, &self.signer),
            &self.signature,
        )
    }

    /// Идентификатор: SHA-256 от подписываемых байт. Одинаковые по смыслу
    /// транзакции получают один id, поэтому повтор легко распознать.
    pub fn id(&self) -> String {
        hex::encode(Sha256::digest(Self::signing_bytes(&self.payload, &self.signer)))
    }

    pub fn kind(&self) -> &'static str {
        match self.payload {
            TxPayload::RegisterStudent { .. } => "RegisterStudent",
            TxPayload::Attendance { .. } => "Attendance",
            TxPayload::Grade { .. } => "Grade",
            TxPayload::Purchase { .. } => "Purchase",
        }
    }
}

/// Строка, которую телефон подписывает при отметке на паре.
pub fn checkin_message(lesson_id: &str, code: &str, student: &str) -> String {
    format!("unicoin|checkin|{lesson_id}|{code}|{student}")
}

/// Строка, которую телефон подписывает при покупке.
pub fn purchase_message(item: &str, price: u64, nonce: u64, student: &str) -> String {
    format!("unicoin|purchase|{item}|{price}|{nonce}|{student}")
}

/// Короткий код заказа, который студент показывает при получении:
/// первые 6 символов id транзакции покупки.
pub fn order_code(tx_id: &str) -> String {
    tx_id.chars().take(6).collect::<String>().to_uppercase()
}

/// Код из QR: только буквы и цифры, до 16 символов.
pub fn is_valid_code(code: &str) -> bool {
    (1..=16).contains(&code.len()) && code.bytes().all(|c| c.is_ascii_alphanumeric())
}
