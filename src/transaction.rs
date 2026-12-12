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
    /// Оплата парковки: −часы × тариф монет. Нумерация общая с покупками.
    /// Госномер в цепочку не пишется: это персональные данные, их хранит
    /// узел, принявший оплату.
    Parking { hours: u32, price: u64, nonce: u64 },
    /// Хеш данных студента, которые хранятся вне цепочки (ЕНТ, прошлые
    /// семестры, группа). По нему любой проверит, что эти данные не меняли.
    /// `version` — прошлая + 1: старую запись нельзя отправить повторно
    /// и так откатить профиль к прежней версии.
    ProfileAnchor { student: String, profile_hash: String, version: u64 },
    /// Исправление уже поставленной оценки. Две подписи: преподаватель
    /// предмета подписывает само исправление ([`correction_message`]),
    /// учебная часть деканата подписывает транзакцию целиком.
    /// `revision` — номер исправления этой оценки (прошлый + 1).
    GradeCorrection {
        student: String,
        subject: String,
        part: SemesterPart,
        old_points: u32,
        new_points: u32,
        revision: u32,
        reason: String,
        teacher: String,
        teacher_signature: String,
    },
    /// Домашнее задание с дедлайном (секунды Unix). Подписывает преподаватель предмета.
    Assignment {
        id: String,
        subject: String,
        title: String,
        deadline: u64,
    },
    /// Сдача задания: SHA-256 файла. Сам файл остаётся у студента, а блок
    /// фиксирует, что именно этот файл существовал к этому времени.
    Submission { assignment: String, file_hash: String },
    /// Перенос студента на новый ключ (новый телефон): баланс, оценки
    /// и бейджи переходят на `new`, ключ `old` отключается.
    /// Подписывает преподаватель или учебная часть.
    MigrateStudent { old: String, new: String },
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
            TxPayload::Parking { hours, price, nonce } => parking_message(*hours, *price, *nonce, signer),
            TxPayload::ProfileAnchor {
                student,
                profile_hash,
                version,
            } => format!("unicoin|profile|{student}|{version}|{profile_hash}|{signer}"),
            TxPayload::GradeCorrection {
                student,
                subject,
                part,
                old_points,
                new_points,
                revision,
                reason,
                teacher,
                teacher_signature,
            } => format!(
                "unicoin|correction-approve|{}|{teacher_signature}|{signer}",
                correction_message(student, subject, *part, *old_points, *new_points, *revision, reason, teacher)
            ),
            TxPayload::Assignment {
                id,
                subject,
                title,
                deadline,
            } => format!("unicoin|assignment|{id}|{subject}|{}|{deadline}|{signer}", text_hash(title)),
            TxPayload::Submission { assignment, file_hash } => submission_message(assignment, file_hash, signer),
            TxPayload::MigrateStudent { old, new } => format!("unicoin|migrate|{old}|{new}|{signer}"),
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
            TxPayload::Parking { .. } => "Parking",
            TxPayload::ProfileAnchor { .. } => "ProfileAnchor",
            TxPayload::GradeCorrection { .. } => "GradeCorrection",
            TxPayload::Assignment { .. } => "Assignment",
            TxPayload::Submission { .. } => "Submission",
            TxPayload::MigrateStudent { .. } => "MigrateStudent",
        }
    }
}

/// SHA-256 произвольного текста в hex. Свободный текст (причина исправления,
/// название задания) входит в подписываемую строку только хешем: в нём могут
/// быть любые символы, включая разделитель `|`.
pub fn text_hash(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

/// Строка, которую подписывает преподаватель, предлагая исправление оценки.
#[allow(clippy::too_many_arguments)]
pub fn correction_message(
    student: &str,
    subject: &str,
    part: SemesterPart,
    old_points: u32,
    new_points: u32,
    revision: u32,
    reason: &str,
    teacher: &str,
) -> String {
    format!(
        "unicoin|correction|{student}|{subject}|{}|{old_points}|{new_points}|{revision}|{}|{teacher}",
        part.as_str(),
        text_hash(reason)
    )
}

/// Строка, которую телефон подписывает при сдаче задания.
pub fn submission_message(assignment: &str, file_hash: &str, student: &str) -> String {
    format!("unicoin|submit|{assignment}|{file_hash}|{student}")
}

/// SHA-256 в hex: 64 символа `0-9a-f`.
pub fn is_hex_hash(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

/// Строка, которую телефон подписывает при оплате парковки.
pub fn parking_message(hours: u32, price: u64, nonce: u64, student: &str) -> String {
    format!("unicoin|parking|{hours}|{price}|{nonce}|{student}")
}

/// Строка, которой телефон доказывает, что ключ его, когда просит транскрипт.
pub fn transcript_access_message(student: &str, timestamp: u64) -> String {
    format!("unicoin|transcript|{student}|{timestamp}")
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
