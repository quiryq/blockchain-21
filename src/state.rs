//! Состояние системы. Нигде не хранится, а строится проходом по цепочке:
//! зарегистрированные студенты, балансы, оценки и их исправления, посещения,
//! задания и сдачи, заказы, оплаты парковки, хеши профилей и бейджи.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use crate::config::ChainConfig;
use crate::time::parse_date;
use crate::transaction::{Mark, SemesterPart, Transaction, TxPayload};
use crate::{ATTENDANCE_REWARD, STREAK_BONUS, STREAK_LENGTH};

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
    pub parkings: Vec<ParkingPayment>,
    pub assignments: BTreeMap<String, AssignmentInfo>,
    pub submissions: Vec<SubmissionInfo>,
    pub corrections: Vec<CorrectionInfo>,
    /// Старый ключ → новый: перенесённые студенты. Старый ключ больше
    /// ничего не может и не регистрируется заново.
    pub migrations: BTreeMap<String, String>,
    /// Товар → сколько продано (для остатков).
    pub sold: BTreeMap<String, u32>,
}

#[derive(Debug, Clone, Default)]
pub struct StudentState {
    /// Все начисления − все траты.
    pub balance: u64,
    /// `nonce` последней траты (покупки или парковки).
    pub nonce: u64,
    pub grades: BTreeMap<(String, SemesterPart), u32>,
    /// Сколько раз исправляли оценку (предмет, часть семестра).
    pub corrections: BTreeMap<(String, SemesterPart), u32>,
    pub visits: Vec<Visit>,
    pub history: Vec<HistoryEntry>,
    /// Предмет → сколько пар подряд студент посетил без пропусков.
    pub streaks: BTreeMap<String, u32>,
    pub streak_bonuses: u32,
    pub purchases: u32,
    pub on_time_submissions: u32,
    /// Последний хеш профиля (данных вне цепочки) и где он записан.
    pub profile_anchor: Option<ProfileAnchor>,
    /// id бейджа → где получен.
    pub badges: BTreeMap<String, Option<Location>>,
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
    /// Положительное — начисление, отрицательное — трата или списание.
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

#[derive(Debug, Clone)]
pub struct ParkingPayment {
    /// id транзакции оплаты: по нему узел находит госномер.
    pub id: String,
    pub student: String,
    pub hours: u32,
    pub price: u64,
    pub at: Option<Location>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileAnchor {
    pub hash: String,
    pub version: u64,
    pub at: Option<Location>,
}

#[derive(Debug, Clone)]
pub struct AssignmentInfo {
    pub id: String,
    pub subject: String,
    pub title: String,
    pub deadline: u64,
    pub teacher: String,
    pub at: Option<Location>,
}

#[derive(Debug, Clone)]
pub struct SubmissionInfo {
    pub id: String,
    pub assignment: String,
    pub student: String,
    pub file_hash: String,
    pub at: Option<Location>,
}

impl SubmissionInfo {
    /// Сдано до дедлайна? `None` — ещё не в блоке, время неизвестно.
    pub fn on_time(&self, deadline: u64) -> Option<bool> {
        self.at.map(|a| a.timestamp <= deadline)
    }
}

#[derive(Debug, Clone)]
pub struct CorrectionInfo {
    pub id: String,
    pub student: String,
    pub subject: String,
    pub part: SemesterPart,
    pub old_points: u32,
    pub new_points: u32,
    pub reason: String,
    pub teacher: String,
    pub dean: String,
    pub at: Option<Location>,
}

/// Бейдж: нельзя передать и нельзя купить, выдаётся правилом.
pub struct BadgeDef {
    pub id: &'static str,
    pub title: &'static str,
    pub description: &'static str,
}

pub const BADGES: [BadgeDef; 8] = [
    BadgeDef { id: "first-lesson", title: "Первая пара", description: "Отметиться на первой паре" },
    BadgeDef { id: "streak", title: "Серия", description: "3 пары подряд по одному предмету без пропусков" },
    BadgeDef { id: "marathon", title: "Марафон", description: "6 пар подряд по одному предмету без пропусков" },
    BadgeDef { id: "all-parts", title: "Все аттестации", description: "Получить Атт 1, Атт 2 и Финал по предмету" },
    BadgeDef { id: "excellent", title: "Отличник", description: "Закрыть предмет на A (95+ баллов)" },
    BadgeDef { id: "first-purchase", title: "Первая покупка", description: "Купить что-нибудь в магазине" },
    BadgeDef { id: "on-time", title: "Вовремя", description: "Сдать задание до дедлайна" },
    BadgeDef { id: "saver", title: "Копилка", description: "Накопить 200 монет" },
];

impl StudentState {
    /// Выдаёт бейджи, условия которых выполнены сейчас. Полученный бейдж
    /// остаётся навсегда, даже если условие потом перестанет выполняться.
    fn award_badges(&mut self, at: Option<Location>) {
        let completed: Vec<u32> = {
            let mut by_subject: BTreeMap<&String, (usize, u32)> = BTreeMap::new();
            for ((subject, _), points) in &self.grades {
                let e = by_subject.entry(subject).or_default();
                e.0 += 1;
                e.1 += points;
            }
            by_subject
                .values()
                .filter(|(parts, _)| *parts == SemesterPart::ALL.len())
                .map(|(_, total)| *total)
                .collect()
        };
        let earned = [
            ("first-lesson", !self.visits.is_empty()),
            ("streak", self.streak_bonuses > 0),
            ("marathon", self.streaks.values().any(|s| *s >= 2 * STREAK_LENGTH)),
            ("all-parts", !completed.is_empty()),
            ("excellent", completed.iter().any(|t| *t >= 95)),
            ("first-purchase", self.purchases > 0),
            ("on-time", self.on_time_submissions > 0),
            ("saver", self.balance >= 200),
        ];
        for (id, ok) in earned {
            if ok {
                self.badges.entry(id.to_owned()).or_insert(at);
            }
        }
    }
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
        // Студенты, у которых после транзакции стоит пересчитать бейджи.
        let mut touched: Vec<String> = Vec::new();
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
                let subject_name = config.subject_name(subject);
                let present: BTreeSet<&String> = entries.iter().map(|e| &e.student).collect();
                // Пропустил пару — серия по этому предмету начинается заново.
                for (key, s) in self.students.iter_mut() {
                    if !present.contains(key) {
                        s.streaks.remove(subject);
                    }
                }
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
                        description: format!("Пара: {subject_name}, {date}"),
                        at,
                    });
                    let streak = s.streaks.entry(subject.clone()).or_default();
                    *streak += 1;
                    if streak.is_multiple_of(STREAK_LENGTH) {
                        s.balance += STREAK_BONUS;
                        s.streak_bonuses += 1;
                        s.history.push(HistoryEntry {
                            amount: STREAK_BONUS as i64,
                            description: format!("Бонус: {STREAK_LENGTH} пары подряд по {subject_name}"),
                            at,
                        });
                    }
                    touched.push(entry.student.clone());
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
                touched.push(student.clone());
            }
            TxPayload::Purchase { item, price, nonce } => {
                self.spend(&tx.signer, *price, *nonce, format!("Покупка: {}", config.item_name(item)), at);
                if let Some(s) = self.students.get_mut(&tx.signer) {
                    s.purchases += 1;
                }
                *self.sold.entry(item.clone()).or_default() += 1;
                self.orders.push(Order {
                    id: tx.id(),
                    student: tx.signer.clone(),
                    item: item.clone(),
                    price: *price,
                    at,
                });
                touched.push(tx.signer.clone());
            }
            TxPayload::Parking { hours, price, nonce } => {
                self.spend(&tx.signer, *price, *nonce, format!("Парковка: {hours} ч"), at);
                self.parkings.push(ParkingPayment {
                    id: tx.id(),
                    student: tx.signer.clone(),
                    hours: *hours,
                    price: *price,
                    at,
                });
            }
            TxPayload::ProfileAnchor {
                student,
                profile_hash,
                version,
            } => {
                let s = self.students.entry(student.clone()).or_default();
                s.profile_anchor = Some(ProfileAnchor {
                    hash: profile_hash.clone(),
                    version: *version,
                    at,
                });
            }
            TxPayload::GradeCorrection {
                student,
                subject,
                part,
                old_points,
                new_points,
                reason,
                teacher,
                ..
            } => {
                let s = self.students.entry(student.clone()).or_default();
                s.grades.insert((subject.clone(), *part), *new_points);
                *s.corrections.entry((subject.clone(), *part)).or_default() += 1;
                // Повышение — доначисление, понижение — списание, но не ниже нуля:
                // уже потраченные монеты не возвращаются.
                let delta = if new_points >= old_points {
                    let up = u64::from(new_points - old_points);
                    s.balance += up;
                    up as i64
                } else {
                    let down = u64::from(old_points - new_points).min(s.balance);
                    s.balance -= down;
                    -(down as i64)
                };
                s.history.push(HistoryEntry {
                    amount: delta,
                    description: format!(
                        "Исправление: {}, {} {old_points} → {new_points} ({reason})",
                        part.label(),
                        config.subject_name(subject)
                    ),
                    at,
                });
                self.corrections.push(CorrectionInfo {
                    id: tx.id(),
                    student: student.clone(),
                    subject: subject.clone(),
                    part: *part,
                    old_points: *old_points,
                    new_points: *new_points,
                    reason: reason.clone(),
                    teacher: teacher.clone(),
                    dean: tx.signer.clone(),
                    at,
                });
                touched.push(student.clone());
            }
            TxPayload::Assignment {
                id,
                subject,
                title,
                deadline,
            } => {
                self.assignments.insert(
                    id.clone(),
                    AssignmentInfo {
                        id: id.clone(),
                        subject: subject.clone(),
                        title: title.clone(),
                        deadline: *deadline,
                        teacher: tx.signer.clone(),
                        at,
                    },
                );
            }
            TxPayload::Submission { assignment, file_hash } => {
                let info = SubmissionInfo {
                    id: tx.id(),
                    assignment: assignment.clone(),
                    student: tx.signer.clone(),
                    file_hash: file_hash.clone(),
                    at,
                };
                let deadline = self.assignments.get(assignment).map_or(0, |a| a.deadline);
                if info.on_time(deadline) == Some(true)
                    && let Some(s) = self.students.get_mut(&tx.signer)
                {
                    s.on_time_submissions += 1;
                }
                self.submissions.push(info);
                touched.push(tx.signer.clone());
            }
            TxPayload::MigrateStudent { old, new } => {
                let mut s = self.students.remove(old).unwrap_or_default();
                s.history.push(HistoryEntry {
                    amount: 0,
                    description: "Перенос на новый телефон: баланс, оценки и бейджи сохранены".into(),
                    at,
                });
                self.students.insert(new.clone(), s);
                self.migrations.insert(old.clone(), new.clone());
                // История заказов, парковок и сдач переходит к новому ключу.
                for o in self.orders.iter_mut().filter(|o| o.student == *old) {
                    o.student = new.clone();
                }
                for p in self.parkings.iter_mut().filter(|p| p.student == *old) {
                    p.student = new.clone();
                }
                for x in self.submissions.iter_mut().filter(|x| x.student == *old) {
                    x.student = new.clone();
                }
                for c in self.corrections.iter_mut().filter(|c| c.student == *old) {
                    c.student = new.clone();
                }
            }
        }
        for key in touched {
            if let Some(s) = self.students.get_mut(&key) {
                s.award_badges(at);
            }
        }
    }

    fn spend(&mut self, student: &str, price: u64, nonce: u64, description: String, at: Option<Location>) {
        let s = self.students.entry(student.to_owned()).or_default();
        s.balance = s.balance.saturating_sub(price);
        s.nonce = nonce;
        s.history.push(HistoryEntry {
            amount: -(price as i64),
            description,
            at,
        });
    }
}
