//! Состояние системы. Нигде не хранится, а строится проходом по цепочке:
//! зарегистрированные студенты, балансы, оценки, посещения и заказы.

use std::collections::{BTreeMap, HashSet};

use crate::ATTENDANCE_REWARD;
use crate::config::ChainConfig;
use crate::time::parse_date;
use crate::transaction::{Mark, SemesterPart, Transaction, TxPayload};

/// Где транзакция попала в цепочку. `None` — ещё ждёт в очереди.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Location {
    pub block: u64,
    pub timestamp: u64,
}

#[derive(Debug, Clone, Default)]
pub struct State {
    pub students: BTreeMap<String, StudentState>,
    /// `lesson_id` всех закрытых пар: каждая пара записывается один раз.
    pub lessons: HashSet<String>,
    pub orders: Vec<Order>,
}

#[derive(Debug, Clone, Default)]
pub struct StudentState {
    /// Все начисления − все покупки.
    pub balance: u64,
    /// `nonce` последней покупки.
    pub nonce: u64,
    pub grades: BTreeMap<(String, SemesterPart), u32>,
    pub visits: Vec<Visit>,
    pub history: Vec<HistoryEntry>,
}

#[derive(Debug, Clone)]
pub struct Visit {
    pub lesson_id: String,
    pub subject: String,
    pub date: String,
    pub part: SemesterPart,
    pub manual: bool,
}

#[derive(Debug, Clone)]
pub struct HistoryEntry {
    /// Положительное — начисление, отрицательное — покупка.
    pub amount: i64,
    pub description: String,
    pub at: Option<Location>,
}

#[derive(Debug, Clone)]
pub struct Order {
    /// id транзакции покупки.
    pub id: String,
    pub student: String,
    pub item: String,
    pub price: u64,
    pub at: Option<Location>,
}

impl State {
    pub fn is_registered(&self, key: &str) -> bool {
        self.students.contains_key(key)
    }

    pub fn student(&self, key: &str) -> Option<&StudentState> {
        self.students.get(key)
    }

    /// Применяет уже проверенную транзакцию.
    pub fn apply(&mut self, tx: &Transaction, config: &ChainConfig, at: Option<Location>) {
        match &tx.payload {
            TxPayload::RegisterStudent { student } => {
                self.students.entry(student.clone()).or_default();
            }
            TxPayload::Attendance {
                lesson_id,
                subject,
                date,
                entries,
            } => {
                self.lessons.insert(lesson_id.clone());
                let part = parse_date(date).map_or(SemesterPart::Att1, |d| config.semester_part(d));
                let description = format!("Пара: {}, {date}", config.subject_name(subject));
                for entry in entries {
                    let s = self.students.entry(entry.student.clone()).or_default();
                    s.balance += ATTENDANCE_REWARD;
                    s.visits.push(Visit {
                        lesson_id: lesson_id.clone(),
                        subject: subject.clone(),
                        date: date.clone(),
                        part,
                        manual: entry.mark == Mark::Manual,
                    });
                    s.history.push(HistoryEntry {
                        amount: ATTENDANCE_REWARD as i64,
                        description: description.clone(),
                        at,
                    });
                }
            }
            TxPayload::Grade {
                student,
                subject,
                part,
                points,
            } => {
                let s = self.students.entry(student.clone()).or_default();
                s.balance += u64::from(*points);
                s.grades.insert((subject.clone(), *part), *points);
                s.history.push(HistoryEntry {
                    amount: i64::from(*points),
                    description: format!("{}: {}", part.label(), config.subject_name(subject)),
                    at,
                });
            }
            TxPayload::Purchase { item, price, nonce } => {
                let s = self.students.entry(tx.signer.clone()).or_default();
                s.balance = s.balance.saturating_sub(*price);
                s.nonce = *nonce;
                s.history.push(HistoryEntry {
                    amount: -(*price as i64),
                    description: format!("Покупка: {}", config.item_name(item)),
                    at,
                });
                self.orders.push(Order {
                    id: tx.id(),
                    student: tx.signer.clone(),
                    item: item.clone(),
                    price: *price,
                    at,
                });
            }
        }
    }
}
