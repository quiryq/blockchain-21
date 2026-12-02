//! Правила проверки транзакций, блоков и цепочки целиком.
//! Их выполняет каждый узел сам, никому не доверяя на слово.

use std::collections::HashSet;

use thiserror::Error;

use crate::block::Block;
use crate::config::{ChainConfig, is_valid_id};
use crate::keys::{is_valid_public_key, verify_signature};
use crate::short;
use crate::state::{Location, State};
use crate::time::parse_date;
use crate::transaction::{Mark, SemesterPart, Transaction, TxPayload, checkin_message, is_valid_code};
use crate::MAX_CLOCK_DRIFT;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TxError {
    #[error("подпись транзакции недействительна")]
    InvalidSignature,
    #[error("{kind} может подписать только преподаватель")]
    NotTeacher { kind: &'static str },
    #[error("покупку может подписать только зарегистрированный студент")]
    NotStudent,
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
    #[error("недостаточно монет: на счёте {balance}, нужно {price}")]
    InsufficientFunds { balance: u64, price: u64 },
    #[error("неверный nonce покупки: ожидался {expected}, получен {got}")]
    InvalidNonce { expected: u64, got: u64 },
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

/// Проверяет транзакцию относительно текущего состояния.
pub fn validate_tx(tx: &Transaction, state: &State, config: &ChainConfig) -> Result<(), TxError> {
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
    let require_student = |key: &str| {
        if state.is_registered(key) {
            Ok(())
        } else {
            Err(TxError::UnknownStudent(short(key)))
        }
    };

    match &tx.payload {
        TxPayload::RegisterStudent { student } => {
            require_teacher()?;
            if !is_valid_public_key(student) {
                return Err(TxError::InvalidStudentKey);
            }
            if state.is_registered(student) {
                return Err(TxError::AlreadyRegistered);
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
            check_points(*part, *points)?;
            let already = state
                .student(student)
                .is_some_and(|s| s.grades.contains_key(&(subject.clone(), *part)));
            if already {
                return Err(TxError::GradeAlreadySet { part: part.label() });
            }
        }

        TxPayload::Purchase { item, price, nonce } => {
            let Some(student) = state.student(&tx.signer) else {
                return Err(TxError::NotStudent);
            };
            let Some(catalog) = config.item(item) else {
                return Err(TxError::UnknownItem(item.clone()));
            };
            if *price != catalog.price {
                return Err(TxError::PriceMismatch {
                    expected: catalog.price,
                    got: *price,
                });
            }
            let expected = student.nonce + 1;
            if *nonce != expected {
                return Err(TxError::InvalidNonce { expected, got: *nonce });
            }
            if student.balance < *price {
                return Err(TxError::InsufficientFunds {
                    balance: student.balance,
                    price: *price,
                });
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
    for (position, tx) in block.transactions.iter().enumerate() {
        validate_tx(tx, &state, config)
            .map_err(|error| BlockError::InvalidTransaction { position, error })?;
        state.apply(tx, config, at);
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
    let mut state = State::default();
    let mut prev = genesis;
    for (i, block) in rest.iter().enumerate() {
        state = validate_block(block, prev, &state, config, now)
            .map_err(|error| ChainError::InvalidBlock { position: i + 1, error })?;
        prev = block;
    }
    Ok(state)
}
