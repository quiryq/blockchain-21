//! Состояние системы. Нигде не хранится, а строится проходом по цепочке:
//! зарегистрированные студенты и сотрудники, счета в тенге, оценки и их
//! исправления, посещения, задания и сдачи, заказы, оплаты парковки, хеши
//! профилей, бейджи, смарт-контракты, дела и выданные документы.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use crate::config::ChainConfig;
use crate::contract::{Case, Contract, Document};
use crate::money::{Ledger, PARKING, Purse, SHOP, UNIVERSITY};
use crate::time::parse_date;
use crate::transaction::{Mark, SemesterPart, Transaction, TxPayload, case_id};
use crate::validation::TxError;
use crate::{ATTENDANCE_REWARD, STREAK_BONUS, STREAK_LENGTH};

/// Где транзакция попала в цепочку. `None` — ещё ждёт в очереди.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Location {
    pub block: u64,
    pub timestamp: u64,
}

#[derive(Debug, Clone, Default)]
pub struct State {
    /// Время, по которому живут контракты: время блока, а для очереди —
    /// текущее время узла.
    pub now: u64,
    pub ledger: Ledger,
    /// Номер последней операции каждого ключа (покупки, переводы, вызовы).
    pub nonces: BTreeMap<String, u64>,
    pub employees: BTreeSet<String>,
    pub contracts: BTreeMap<String, Contract>,
    pub cases: BTreeMap<String, Case>,
    pub documents: BTreeMap<String, Document>,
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
    pub grades: BTreeMap<(String, SemesterPart), u32>,
    /// Сколько раз исправляли оценку (предмет, часть семестра).
    pub corrections: BTreeMap<(String, SemesterPart), u32>,
    pub visits: Vec<Visit>,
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
    BadgeDef { id: "saver", title: "Копилка", description: "Накопить 4 000 ₸" },
];

impl StudentState {
    /// Выдаёт бейджи, условия которых выполнены сейчас. Полученный бейдж
    /// остаётся навсегда, даже если условие потом перестанет выполняться.
    fn award_badges(&mut self, balance: u64, saver: u64, at: Option<Location>) {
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
            ("saver", balance >= saver),
        ];
        for (id, ok) in earned {
            if ok {
                self.badges.entry(id.to_owned()).or_insert(at);
            }
        }
    }
}

/// Так в истории счёта называется выпуск, записанный в `genesis.json`.
pub const INITIAL_ISSUE: &str = "Стартовый выпуск";

/// Сколько баллов нужно накопить (в тенге по курсу) для бейджа «Копилка».
const SAVER_POINTS: u64 = 200;

impl State {
    /// Состояние до первого блока: только стартовый выпуск из `genesis.json`.
    pub fn genesis(config: &ChainConfig) -> Self {
        let mut state = State {
            now: config.genesis.network_start,
            ..State::default()
        };
        let initial = config.genesis.initial_issue;
        if initial > 0 {
            state.ledger.issued = initial;
            state.ledger.credit(UNIVERSITY, Purse::free(initial));
            state.ledger.note(UNIVERSITY, initial as i64, INITIAL_ISSUE, false, None);
        }
        state
    }

    /// Баланс счёта в тенге.
    pub fn balance(&self, account: &str) -> u64 {
        self.ledger.balance(account)
    }

    pub fn nonce(&self, key: &str) -> u64 {
        self.nonces.get(key).copied().unwrap_or(0)
    }

    /// Студент или сотрудник: может держать и тратить деньги.
    pub fn is_person(&self, key: &str) -> bool {
        self.is_registered(key) || self.employees.contains(key)
    }

    /// Главный инвариант: все деньги в системе = выпущено − погашено.
    pub fn money_is_conserved(&self) -> bool {
        self.ledger.sum() + self.locked_money() == self.ledger.issued - self.ledger.redeemed
    }

    /// Меняет уже поставленную оценку. `rate` — тенге за балл (0 — без доплаты).
    #[allow(clippy::too_many_arguments)]
    pub fn change_grade(
        &mut self,
        student: &str,
        subject: &str,
        part: SemesterPart,
        old: u32,
        new: u32,
        rate: u64,
        reason: &str,
        config: &ChainConfig,
        at: Option<Location>,
    ) {
        let Some(s) = self.students.get_mut(student) else {
            return;
        };
        s.grades.insert((subject.to_owned(), part), new);
        *s.corrections.entry((subject.to_owned(), part)).or_default() += 1;
        let text = format!(
            "Исправление: {}, {} {old} → {new} ({reason})",
            part.label(),
            config.subject_name(subject)
        );
        if new >= old {
            let up = u64::from(new - old) * rate;
            if up > 0 {
                self.ledger.reward(student, up, &text, at);
            } else {
                self.ledger.note(student, 0, text, false, at);
            }
        } else {
            let down = self.ledger.claw_back(student, u64::from(old - new) * rate);
            self.ledger.note(student, -(down as i64), text, true, at);
        }
    }

    pub fn is_registered(&self, key: &str) -> bool {
        self.students.contains_key(key)
    }

    pub fn student(&self, key: &str) -> Option<&StudentState> {
        self.students.get(key)
    }

    /// Применяет транзакцию, прошедшую `check_tx`. Ошибку может вернуть только
    /// смарт-контракт — тогда состояние не меняется.
    pub fn apply(&mut self, tx: &Transaction, config: &ChainConfig, at: Option<Location>) -> Result<(), TxError> {
        let rate = config.genesis.tenge_per_point;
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
                    s.visits.push(Visit {
                        lesson_id: lesson_id.clone(),
                        subject: subject.clone(),
                        date: date.clone(),
                        part,
                        manual: entry.mark == Mark::Manual,
                    });
                    let streak = s.streaks.entry(subject.clone()).or_default();
                    *streak += 1;
                    let bonus = streak.is_multiple_of(STREAK_LENGTH);
                    if bonus {
                        s.streak_bonuses += 1;
                    }
                    let student = &entry.student;
                    self.ledger
                        .reward(student, ATTENDANCE_REWARD * rate, &format!("Пара: {subject_name}, {date}"), at);
                    if bonus {
                        let text = format!("Бонус: {STREAK_LENGTH} пары подряд по {subject_name}");
                        self.ledger.reward(student, STREAK_BONUS * rate, &text, at);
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
                s.grades.insert((subject.clone(), *part), *points);
                let text = format!("{}: {}, {points} б.", part.label(), config.subject_name(subject));
                self.ledger.reward(student, u64::from(*points) * rate, &text, at);
                touched.push(student.clone());
            }
            TxPayload::Purchase { item, price, nonce } => {
                self.spend(tx, SHOP, *price, *nonce, format!("Покупка: {}", config.item_name(item)), at)?;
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
                self.spend(tx, PARKING, *price, *nonce, format!("Парковка: {hours} ч"), at)?;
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
                self.change_grade(student, subject, *part, *old_points, *new_points, rate, reason, config, at);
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
                let s = self.students.remove(old).unwrap_or_default();
                self.students.insert(new.clone(), s);
                self.ledger.migrate(old, new);
                self.ledger
                    .note(new, 0, "Перенос на новый телефон: счёт, оценки и бейджи сохранены", false, at);
                if let Some(nonce) = self.nonces.remove(old) {
                    self.nonces.insert(new.clone(), nonce);
                }
                self.migrate_cases(old, new);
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
            TxPayload::Issue { amount, basis, .. } => self.ledger.issue(*amount, basis, at),
            TxPayload::Redeem { account, amount, nonce } => {
                self.ledger.withdraw(account, *amount, false).map_err(TxError::Money)?;
                self.ledger.redeemed += amount;
                self.ledger
                    .note(account, -(*amount as i64), "Погашение: вывод в обычные тенге", false, at);
                self.nonces.insert(tx.signer.clone(), *nonce);
            }
            TxPayload::Transfer { to, amount, nonce } => {
                self.ledger.pay(&tx.signer, to, *amount, false).map_err(TxError::Money)?;
                self.ledger.note(&tx.signer, -(*amount as i64), "Перевод", false, at);
                self.ledger.note(to, *amount as i64, "Перевод получен", false, at);
                self.nonces.insert(tx.signer.clone(), *nonce);
                touched.push(to.clone());
            }
            TxPayload::RegisterEmployee { employee } => {
                self.employees.insert(employee.clone());
            }
            TxPayload::DeployContract { id, code, params, nonce } => {
                self.deploy_contract(id, code, params, &tx.signer, at).map_err(TxError::Contract)?;
                self.nonces.insert(tx.signer.clone(), *nonce);
            }
            TxPayload::FundContract { contract, amount, nonce } => {
                let money = self
                    .ledger
                    .withdraw(UNIVERSITY, *amount, true)
                    .map_err(TxError::Money)?;
                if let Some(c) = self.contracts.get_mut(contract) {
                    c.pool.add(money);
                    let text = format!("В кассу контракта «{}»", c.current().title);
                    self.ledger.note(UNIVERSITY, -(*amount as i64), text, false, at);
                }
                self.nonces.insert(tx.signer.clone(), *nonce);
            }
            TxPayload::OpenCase { contract, args, nonce } => {
                let id = case_id(&tx.id());
                self.open_case(config, contract, args, &tx.signer, &id, at)
                    .map_err(TxError::Contract)?;
                self.nonces.insert(tx.signer.clone(), *nonce);
            }
            TxPayload::CallCase { case, action, args, nonce } => {
                self.call_case(config, case, action, args, &tx.signer, at)
                    .map_err(TxError::Contract)?;
                self.nonces.insert(tx.signer.clone(), *nonce);
            }
            TxPayload::RunDeadline { case, .. } => self.run_deadline(config, case, at),
        }
        // Контракт или выпуск могли пополнить фонд — гасим долги за баллы.
        if !self.ledger.debts.is_empty() {
            self.ledger.settle_debts(at);
        }
        for key in touched {
            let balance = self.ledger.balance(&key);
            if let Some(s) = self.students.get_mut(&key) {
                s.award_badges(balance, SAVER_POINTS * rate, at);
            }
        }
        Ok(())
    }

    /// Оплата организации. Здесь можно тратить и маркированные тенге.
    fn spend(
        &mut self,
        tx: &Transaction,
        to: &str,
        price: u64,
        nonce: u64,
        description: String,
        at: Option<Location>,
    ) -> Result<(), TxError> {
        self.ledger.pay(&tx.signer, to, price, true).map_err(TxError::Money)?;
        self.ledger.note(to, price as i64, description.clone(), false, at);
        self.ledger.note(&tx.signer, -(price as i64), description, false, at);
        self.nonces.insert(tx.signer.clone(), nonce);
        Ok(())
    }
}
