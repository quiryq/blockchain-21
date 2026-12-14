//! Правила проверки транзакций, блоков и цепочки целиком.
//! Их выполняет каждый узел сам, никому не доверяя на слово.

use std::collections::HashSet;

use thiserror::Error;

use crate::block::Block;
use crate::config::{ChainConfig, is_valid_id};
use crate::contract::{MAX_CODE, valid_args};
use crate::keys::{is_valid_public_key, verify_signature};
use crate::money::{Shortage, controls, institution};
use crate::short;
use crate::state::{Location, State};
use crate::time::parse_date;
use crate::transaction::{
    Mark, SemesterPart, Transaction, TxPayload, checkin_message, correction_message, is_hex_hash, is_valid_code,
};
use crate::MAX_CLOCK_DRIFT;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TxError {
    #[error("подпись транзакции недействительна")]
    InvalidSignature,
    #[error("{kind} может подписать только преподаватель")]
    NotTeacher { kind: &'static str },
    #[error("предмет «{0}» ведёт другой преподаватель")]
    NotTeacherOfSubject(String),
    #[error("тратить тенге может только зарегистрированный студент или сотрудник")]
    NotStudent,
    #[error("{kind} может подписать только {who}")]
    NotAllowed { kind: &'static str, who: &'static str },
    #[error("{0}")]
    Money(Shortage),
    #[error("сумма должна быть от 1 до 1 000 000 000 000 ₸")]
    InvalidAmount,
    #[error("неверный номер выпуска: ожидался {expected}, получен {got}")]
    InvalidSerial { expected: u64, got: u64 },
    #[error("получатель не зарегистрирован")]
    UnknownRecipient,
    #[error("нельзя перевести самому себе")]
    SelfTransfer,
    #[error("такого контракта нет")]
    UnknownContract,
    #[error("такого дела нет")]
    UnknownCase,
    #[error("срок в деле ещё не наступил")]
    NotDue,
    #[error("{0}")]
    Contract(String),
    #[error("парковку можно оплатить на {allowed} ч, а не на {got}")]
    InvalidParkingHours { got: u32, allowed: String },
    #[error("неверный публичный ключ студента")]
    InvalidStudentKey,
    #[error("студент уже зарегистрирован")]
    AlreadyRegistered,
    #[error("студент {0} не зарегистрирован")]
    UnknownStudent(String),
    #[error("предмета «{0}» нет в genesis.json")]
    UnknownSubject(String),
    #[error("поле {0} заполнено неверно")]
    InvalidField(&'static str),
    #[error("пара {0} уже записана в цепочку")]
    DuplicateLesson(String),
    #[error("в списке пары никого нет")]
    EmptyAttendance,
    #[error("студент {0} встречается в списке пары дважды")]
    DuplicateStudent(String),
    #[error("подпись студента {0} под отметкой недействительна")]
    InvalidStudentSignature(String),
    #[error("за «{part}» можно поставить от 0 до {max} баллов, а не {got}")]
    PointsOutOfRange { part: &'static str, max: u32, got: u32 },
    #[error("оценка за «{part}» по этому предмету уже поставлена")]
    GradeAlreadySet { part: &'static str },
    #[error("товара «{0}» нет в магазине")]
    UnknownItem(String),
    #[error("цена не совпадает с каталогом: в каталоге {expected}, в покупке {got}")]
    PriceMismatch { expected: u64, got: u64 },
    #[error("неверный номер операции: ожидался {expected}, получен {got}")]
    InvalidNonce { expected: u64, got: u64 },
    #[error("неверная версия профиля: ожидалась {expected}, получена {got}")]
    InvalidProfileVersion { expected: u64, got: u64 },
    #[error("товар «{0}» закончился")]
    OutOfStock(String),
    #[error("ключ перенесён на новый телефон и больше не используется")]
    KeyMigrated,
    #[error("{kind} может подписать только офис регистратора")]
    NotDean { kind: &'static str },
    #[error("{kind} может подписать только преподаватель или офис регистратора")]
    NotTeacherOrDean { kind: &'static str },
    #[error("оценка за «{part}» ещё не поставлена — исправлять нечего")]
    GradeNotSet { part: &'static str },
    #[error("оценка уже другая: сейчас стоит {current}, а исправление рассчитано на старое значение")]
    StaleCorrection { current: u32 },
    #[error("новая оценка совпадает со старой")]
    GradeUnchanged,
    #[error("неверный номер исправления: ожидался {expected}, получен {got}")]
    InvalidRevision { expected: u32, got: u32 },
    #[error("укажите причину исправления (до 200 символов)")]
    InvalidReason,
    #[error("подпись преподавателя под исправлением недействительна")]
    InvalidTeacherSignature,
    #[error("задания {0} нет")]
    UnknownAssignment(String),
    #[error("задание {0} уже создано")]
    DuplicateAssignment(String),
    #[error("название задания — от 1 до 120 символов")]
    InvalidTitle,
    #[error("этот файл по этому заданию уже сдан")]
    DuplicateSubmission,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum BlockError {
    #[error("index {got} не стыкуется с предыдущим блоком (ожидался {expected})")]
    InvalidIndex { expected: u64, got: u64 },
    #[error("prev_hash не совпадает с хешем предыдущего блока")]
    InvalidPrevHash,
    #[error("hash посчитан неверно: записан {stored}, на самом деле {actual}")]
    InvalidHash { stored: String, actual: String },
    #[error("блок подписал {0}, его нет в списке валидаторов")]
    UnknownValidator(String),
    #[error("слот {slot} принадлежит валидатору «{expected}», а блок подписал «{got}»")]
    WrongSlot { slot: u64, expected: String, got: String },
    #[error("слот {slot} не позже слота предыдущего блока ({prev})")]
    SlotNotAfterPrevious { slot: u64, prev: u64 },
    #[error("слот {slot} ещё не наступил")]
    SlotInFuture { slot: u64 },
    #[error("время блока не попадает в его слот {slot}")]
    TimestampOutsideSlot { slot: u64 },
    #[error("подпись валидатора недействительна")]
    InvalidSignature,
    #[error("в блоке нет транзакций")]
    Empty,
    #[error("транзакция #{position}: {error}")]
    InvalidTransaction { position: usize, error: TxError },
    #[error("деньги не сходятся: на счетах и в контрактах {found} ₸, а выпущено минус погашено {expected} ₸")]
    MoneyMismatch { found: u64, expected: u64 },
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ChainError {
    #[error("цепочка пуста")]
    Empty,
    #[error("блок #0 не совпадает с genesis-блоком из genesis.json и shop.json")]
    InvalidGenesis,
    /// `position` — место блока в цепочке. Поле `index` самого блока
    /// могли подделать, поэтому на него не опираемся.
    #[error("блок #{position} испорчен: {error}")]
    InvalidBlock { position: usize, error: BlockError },
}

/// Больше этого за одну операцию не выпускается и не переводится.
const MAX_AMOUNT: u64 = 1_000_000_000_000;

/// Полная проверка: правила [`check_tx`] и пробный запуск на копии состояния
/// (у смарт-контрактов итог известен только после выполнения).
pub fn validate_tx(tx: &Transaction, state: &State, config: &ChainConfig) -> Result<(), TxError> {
    check_tx(tx, state, config)?;
    match &tx.payload {
        TxPayload::DeployContract { .. } | TxPayload::OpenCase { .. } | TxPayload::CallCase { .. } => {
            state.clone().apply(tx, config, None)
        }
        _ => Ok(()),
    }
}

/// Правила, которые видны без выполнения контракта: подпись, права, суммы.
pub fn check_tx(tx: &Transaction, state: &State, config: &ChainConfig) -> Result<(), TxError> {
    if !tx.verify() {
        return Err(TxError::InvalidSignature);
    }
    let require_teacher = || {
        if config.is_teacher(&tx.signer) {
            Ok(())
        } else {
            Err(TxError::NotTeacher { kind: tx.kind() })
        }
    };
    let require_teacher_or_dean = || {
        if config.is_teacher(&tx.signer) || config.is_dean(&tx.signer) {
            Ok(())
        } else {
            Err(TxError::NotTeacher { kind: tx.kind() })
        }
    };
    let require_role = |role: &str, who: &'static str| {
        if config.has_role(&tx.signer, role) {
            Ok(())
        } else {
            Err(TxError::NotAllowed { kind: tx.kind(), who })
        }
    };
    let check_amount = |amount: u64| {
        if (1..=MAX_AMOUNT).contains(&amount) {
            Ok(())
        } else {
            Err(TxError::InvalidAmount)
        }
    };
    let check_nonce = |nonce: u64| {
        let expected = state.nonce(&tx.signer) + 1;
        if nonce == expected {
            Ok(())
        } else {
            Err(TxError::InvalidNonce { expected, got: nonce })
        }
    };
    let check_funds = |account: &str, amount: u64, marked: bool| {
        state.ledger.check(account, amount, marked).map_err(TxError::Money)
    };
    let require_person = || if state.is_person(&tx.signer) { Ok(()) } else { Err(TxError::NotStudent) };
    let require_student = |key: &str| {
        if state.is_registered(key) {
            Ok(())
        } else {
            Err(TxError::UnknownStudent(short(key)))
        }
    };

    match &tx.payload {
        TxPayload::RegisterStudent { student } => {
            require_teacher_or_dean()?;
            if !is_valid_public_key(student) {
                return Err(TxError::InvalidStudentKey);
            }
            if state.is_person(student) {
                return Err(TxError::AlreadyRegistered);
            }
            if state.migrations.contains_key(student) {
                return Err(TxError::KeyMigrated);
            }
        }

        TxPayload::Attendance {
            lesson_id,
            subject,
            date,
            entries,
        } => {
            require_teacher()?;
            if !is_valid_id(lesson_id) {
                return Err(TxError::InvalidField("lesson_id"));
            }
            if config.subject(subject).is_none() {
                return Err(TxError::UnknownSubject(subject.clone()));
            }
            if !config.teaches(&tx.signer, subject) {
                return Err(TxError::NotTeacherOfSubject(config.subject_name(subject).to_owned()));
            }
            if parse_date(date).is_none() {
                return Err(TxError::InvalidField("date"));
            }
            if entries.is_empty() {
                return Err(TxError::EmptyAttendance);
            }
            if state.lessons.contains(lesson_id) {
                return Err(TxError::DuplicateLesson(lesson_id.clone()));
            }
            let mut seen = HashSet::new();
            for entry in entries {
                require_student(&entry.student)?;
                if !seen.insert(&entry.student) {
                    return Err(TxError::DuplicateStudent(short(&entry.student)));
                }
                if let Mark::Signed { code, signature } = &entry.mark {
                    if !is_valid_code(code) {
                        return Err(TxError::InvalidField("code"));
                    }
                    let message = checkin_message(lesson_id, code, &entry.student);
                    if !verify_signature(&entry.student, message.as_bytes(), signature) {
                        return Err(TxError::InvalidStudentSignature(short(&entry.student)));
                    }
                }
            }
        }

        TxPayload::Grade {
            student,
            subject,
            part,
            points,
        } => {
            require_teacher()?;
            require_student(student)?;
            if config.subject(subject).is_none() {
                return Err(TxError::UnknownSubject(subject.clone()));
            }
            if !config.teaches(&tx.signer, subject) {
                return Err(TxError::NotTeacherOfSubject(config.subject_name(subject).to_owned()));
            }
            check_points(*part, *points)?;
            let already = state
                .student(student)
                .is_some_and(|s| s.grades.contains_key(&(subject.clone(), *part)));
            if already {
                return Err(TxError::GradeAlreadySet { part: part.label() });
            }
        }

        TxPayload::Purchase { item, price, nonce } => {
            require_person()?;
            let Some(catalog) = config.item(item) else {
                return Err(TxError::UnknownItem(item.clone()));
            };
            if *price != catalog.price {
                return Err(TxError::PriceMismatch {
                    expected: catalog.price,
                    got: *price,
                });
            }
            if let Some(stock) = catalog.stock
                && state.sold.get(item).copied().unwrap_or(0) >= stock
            {
                return Err(TxError::OutOfStock(catalog.name.clone()));
            }
            check_nonce(*nonce)?;
            check_funds(&tx.signer, *price, true)?;
        }

        TxPayload::Parking { hours, price, nonce } => {
            require_person()?;
            let tariff = config.parking();
            if !tariff.hours.contains(hours) {
                let allowed: Vec<String> = tariff.hours.iter().map(u32::to_string).collect();
                return Err(TxError::InvalidParkingHours {
                    got: *hours,
                    allowed: allowed.join(", "),
                });
            }
            let expected = u64::from(*hours) * tariff.price_per_hour;
            if *price != expected {
                return Err(TxError::PriceMismatch { expected, got: *price });
            }
            check_nonce(*nonce)?;
            check_funds(&tx.signer, *price, true)?;
        }

        TxPayload::ProfileAnchor {
            student,
            profile_hash,
            version,
        } => {
            require_teacher_or_dean()?;
            require_student(student)?;
            let is_hash = profile_hash.len() == 64
                && profile_hash.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c));
            if !is_hash {
                return Err(TxError::InvalidField("profile_hash"));
            }
            let expected = state
                .student(student)
                .and_then(|s| s.profile_anchor.as_ref())
                .map_or(1, |a| a.version + 1);
            if *version != expected {
                return Err(TxError::InvalidProfileVersion { expected, got: *version });
            }
        }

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
        } => {
            if !config.is_dean(&tx.signer) {
                return Err(TxError::NotDean { kind: tx.kind() });
            }
            require_student(student)?;
            if config.subject(subject).is_none() {
                return Err(TxError::UnknownSubject(subject.clone()));
            }
            if !config.teaches(teacher, subject) {
                return Err(TxError::NotTeacherOfSubject(config.subject_name(subject).to_owned()));
            }
            let s = state.student(student).expect("проверено выше");
            let Some(current) = s.grades.get(&(subject.clone(), *part)).copied() else {
                return Err(TxError::GradeNotSet { part: part.label() });
            };
            if current != *old_points {
                return Err(TxError::StaleCorrection { current });
            }
            check_points(*part, *new_points)?;
            if new_points == old_points {
                return Err(TxError::GradeUnchanged);
            }
            let expected = s.corrections.get(&(subject.clone(), *part)).copied().unwrap_or(0) + 1;
            if *revision != expected {
                return Err(TxError::InvalidRevision { expected, got: *revision });
            }
            if reason.trim().is_empty() || reason.chars().count() > 200 {
                return Err(TxError::InvalidReason);
            }
            let message =
                correction_message(student, subject, *part, *old_points, *new_points, *revision, reason, teacher);
            if !verify_signature(teacher, message.as_bytes(), teacher_signature) {
                return Err(TxError::InvalidTeacherSignature);
            }
        }

        TxPayload::Assignment {
            id,
            subject,
            title,
            deadline: _,
        } => {
            require_teacher()?;
            if !is_valid_id(id) {
                return Err(TxError::InvalidField("id"));
            }
            if config.subject(subject).is_none() {
                return Err(TxError::UnknownSubject(subject.clone()));
            }
            if !config.teaches(&tx.signer, subject) {
                return Err(TxError::NotTeacherOfSubject(config.subject_name(subject).to_owned()));
            }
            if title.trim().is_empty() || title.chars().count() > 120 {
                return Err(TxError::InvalidTitle);
            }
            if state.assignments.contains_key(id) {
                return Err(TxError::DuplicateAssignment(id.clone()));
            }
        }

        TxPayload::Submission { assignment, file_hash } => {
            if !state.is_registered(&tx.signer) {
                return Err(TxError::NotStudent);
            }
            if !state.assignments.contains_key(assignment) {
                return Err(TxError::UnknownAssignment(assignment.clone()));
            }
            if !is_hex_hash(file_hash) {
                return Err(TxError::InvalidField("file_hash"));
            }
            let duplicate = state
                .submissions
                .iter()
                .any(|x| x.student == tx.signer && x.assignment == *assignment && x.file_hash == *file_hash);
            if duplicate {
                return Err(TxError::DuplicateSubmission);
            }
        }

        TxPayload::MigrateStudent { old, new } => {
            if !config.is_teacher(&tx.signer) && !config.is_dean(&tx.signer) {
                return Err(TxError::NotTeacherOrDean { kind: tx.kind() });
            }
            require_student(old)?;
            if !is_valid_public_key(new) || new == old {
                return Err(TxError::InvalidStudentKey);
            }
            if state.is_person(new) {
                return Err(TxError::AlreadyRegistered);
            }
            if state.migrations.contains_key(new) {
                return Err(TxError::KeyMigrated);
            }
        }

        // ---------- цифровой тенге ----------
        TxPayload::Issue { amount, serial, basis } => {
            require_role("issuer", "эмитент — Нацбанк (модель)")?;
            check_amount(*amount)?;
            let expected = state.ledger.issue_serial + 1;
            if *serial != expected {
                return Err(TxError::InvalidSerial { expected, got: *serial });
            }
            if basis.trim().is_empty() || basis.chars().count() > 200 {
                return Err(TxError::InvalidField("basis"));
            }
        }
        TxPayload::Redeem { account, amount, nonce } => {
            if !controls(config, &tx.signer, account) {
                return Err(TxError::NotAllowed { kind: tx.kind(), who: "владелец счёта" });
            }
            if institution(account).is_none() {
                require_person()?;
            }
            check_amount(*amount)?;
            check_nonce(*nonce)?;
            check_funds(account, *amount, false)?;
        }
        TxPayload::Transfer { to, amount, nonce } => {
            require_person()?;
            check_amount(*amount)?;
            if *to == tx.signer {
                return Err(TxError::SelfTransfer);
            }
            // Организациям платят через покупки и контракты, а не переводом:
            // так у каждого платежа есть назначение.
            if !state.is_person(to) {
                return Err(TxError::UnknownRecipient);
            }
            check_nonce(*nonce)?;
            check_funds(&tx.signer, *amount, false)?;
        }
        TxPayload::RegisterEmployee { employee } => {
            require_role("accountant", "бухгалтерия")?;
            if !is_valid_public_key(employee) {
                return Err(TxError::InvalidStudentKey);
            }
            if state.is_person(employee) {
                return Err(TxError::AlreadyRegistered);
            }
            if state.migrations.contains_key(employee) {
                return Err(TxError::KeyMigrated);
            }
        }

        // ---------- смарт-контракты ----------
        TxPayload::DeployContract { id, code, params, nonce } => {
            require_role("rector", "ректорат")?;
            if !is_valid_id(id) {
                return Err(TxError::InvalidField("id"));
            }
            if code.len() > MAX_CODE || !valid_args(params) {
                return Err(TxError::InvalidField("code"));
            }
            check_nonce(*nonce)?;
        }
        TxPayload::FundContract { contract, amount, nonce } => {
            require_role("rector", "ректорат")?;
            if !state.contracts.contains_key(contract) {
                return Err(TxError::UnknownContract);
            }
            check_amount(*amount)?;
            check_nonce(*nonce)?;
            check_funds(crate::money::UNIVERSITY, *amount, true)?;
        }
        TxPayload::OpenCase { contract, args, nonce } => {
            if !state.contracts.contains_key(contract) {
                return Err(TxError::UnknownContract);
            }
            if !valid_args(args) {
                return Err(TxError::InvalidField("args"));
            }
            check_nonce(*nonce)?;
        }
        TxPayload::CallCase { case, action, args, nonce } => {
            if !state.cases.contains_key(case) {
                return Err(TxError::UnknownCase);
            }
            if !is_valid_id(action) || !valid_args(args) {
                return Err(TxError::InvalidField("args"));
            }
            check_nonce(*nonce)?;
        }
        TxPayload::RunDeadline { case, deadline } => {
            require_role("validator", "валидатор")?;
            let Some(c) = state.cases.get(case) else {
                return Err(TxError::UnknownCase);
            };
            if c.closed || c.deadline != Some(*deadline) || *deadline > state.now {
                return Err(TxError::NotDue);
            }
        }
    }
    Ok(())
}

fn check_points(part: SemesterPart, points: u32) -> Result<(), TxError> {
    if points > part.max_points() {
        return Err(TxError::PointsOutOfRange {
            part: part.label(),
            max: part.max_points(),
            got: points,
        });
    }
    Ok(())
}

/// Проверяет блок относительно предыдущего и возвращает состояние после него.
///
/// Правила PoA: подписавший есть в списке валидаторов, слот принадлежит ему,
/// слот позже предыдущего и уже наступил (`now`), время блока лежит внутри
/// слота, подпись верна. Дальше как раньше: `index`, `prev_hash`, хеш
/// и все транзакции по порядку.
///
/// «Сейчас его слот» проверяется не по текущему времени, а по полю `slot`:
/// иначе узел, который догоняет цепочку, отверг бы все старые блоки.
/// Блок нельзя выпустить заранее (слот из будущего отклоняется) и нельзя
/// задним числом вставить между существующими (слоты строго растут).
pub fn validate_block(
    block: &Block,
    prev: &Block,
    state: &State,
    config: &ChainConfig,
    now: u64,
) -> Result<State, BlockError> {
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

    let Some(validator) = config.validator(&block.validator) else {
        return Err(BlockError::UnknownValidator(short(&block.validator)));
    };
    let owner = config.validator_for(block.slot);
    if owner.public_key != block.validator {
        return Err(BlockError::WrongSlot {
            slot: block.slot,
            expected: owner.name.clone(),
            got: validator.name.clone(),
        });
    }
    if block.slot <= prev.slot {
        return Err(BlockError::SlotNotAfterPrevious {
            slot: block.slot,
            prev: prev.slot,
        });
    }
    if config.slot_at(now + MAX_CLOCK_DRIFT).is_none_or(|current| block.slot > current) {
        return Err(BlockError::SlotInFuture { slot: block.slot });
    }
    let start = config.slot_start(block.slot);
    if !(start..start + config.genesis.slot_seconds).contains(&block.timestamp) {
        return Err(BlockError::TimestampOutsideSlot { slot: block.slot });
    }
    if !block.signature_is_valid() {
        return Err(BlockError::InvalidSignature);
    }

    if block.transactions.is_empty() {
        return Err(BlockError::Empty);
    }
    let at = Some(Location {
        block: block.index,
        timestamp: block.timestamp,
    });
    let mut state = state.clone();
    state.now = block.timestamp;
    for (position, tx) in block.transactions.iter().enumerate() {
        check_tx(tx, &state, config)
            .and_then(|()| state.apply(tx, config, at))
            .map_err(|error| BlockError::InvalidTransaction { position, error })?;
    }
    if !state.money_is_conserved() {
        return Err(BlockError::MoneyMismatch {
            found: state.ledger.sum() + state.locked_money(),
            expected: state.ledger.issued - state.ledger.redeemed,
        });
    }
    Ok(state)
}

/// Проходит цепочку от genesis, проверяет каждый блок и заново строит состояние.
pub fn validate_chain(blocks: &[Block], config: &ChainConfig, now: u64) -> Result<State, ChainError> {
    let Some((genesis, rest)) = blocks.split_first() else {
        return Err(ChainError::Empty);
    };
    if *genesis != Block::genesis(config) {
        return Err(ChainError::InvalidGenesis);
    }
    let mut state = State::genesis(config);
    let mut prev = genesis;
    for (i, block) in rest.iter().enumerate() {
        state = validate_block(block, prev, &state, config, now)
            .map_err(|error| ChainError::InvalidBlock { position: i + 1, error })?;
        prev = block;
    }
    Ok(state)
}
