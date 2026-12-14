//! Учебная модель цифрового тенге.
//!
//! Повторяет устройство настоящего (Правила Нацбанка РК № 42 от 29.04.2026):
//! - тенге появляются только выпуском эмитента и исчезают только погашением;
//! - **маркировка**: часть денег можно потратить лишь по заданному маршруту
//!   (магазин, парковка, университет), но нельзя перевести другому человеку;
//! - **холдирование**: деньги лежат в смарт-контракте, пока не выполнено условие.
//!
//! Главный инвариант, который проверяет каждый узел после каждого блока:
//! сумма на всех счетах, в контрактах и под холдом = выпущено − погашено.

use std::collections::BTreeMap;

use crate::config::ChainConfig;
use crate::state::Location;

/// Счёт университета: сюда эмитент зачисляет тенге, отсюда платятся баллы,
/// стипендии и зарплаты.
pub const UNIVERSITY: &str = "university";
/// Счёт кафе и магазина.
pub const SHOP: &str = "shop";
/// Счёт оператора парковки.
pub const PARKING: &str = "parking";
/// Бюджет и пенсионный фонд: сюда уходят удержания из зарплаты.
pub const TAX: &str = "tax";

/// Счета организаций, роль, которая ими распоряжается, и название.
pub const INSTITUTIONS: [(&str, &str, &str); 4] = [
    (UNIVERSITY, "rector", "Университет"),
    (SHOP, "merchant", "Кафе и магазин"),
    (PARKING, "merchant", "Парковка"),
    (TAX, "issuer", "Бюджет и пенсионный фонд"),
];

pub fn institution(id: &str) -> Option<(&'static str, &'static str)> {
    INSTITUTIONS.iter().find(|(i, _, _)| *i == id).map(|(_, role, name)| (*role, *name))
}

/// «52 372 ₸» с неразрывными пробелами — так же, как на страницах.
pub fn tenge(amount: u64) -> String {
    let digits = amount.to_string();
    let mut text = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            text.push('\u{a0}');
        }
        text.push(c);
    }
    text + "\u{a0}₸"
}

/// Деньги на счёте: свободные и маркированные.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Purse {
    pub free: u64,
    pub marked: u64,
}

impl Purse {
    pub fn free(amount: u64) -> Self {
        Purse { free: amount, marked: 0 }
    }

    pub fn marked(amount: u64) -> Self {
        Purse { free: 0, marked: amount }
    }

    pub fn total(self) -> u64 {
        self.free + self.marked
    }

    pub fn add(&mut self, other: Purse) {
        self.free += other.free;
        self.marked += other.marked;
    }

    /// Снимает `amount`. Сначала уходят маркированные (если они здесь
    /// разрешены), потом свободные: так у человека дольше остаются деньги,
    /// которыми он может распоряжаться как хочет.
    pub fn take(&mut self, amount: u64, marked_allowed: bool) -> Option<Purse> {
        let marked = if marked_allowed { amount.min(self.marked) } else { 0 };
        let free = amount - marked;
        if free > self.free {
            return None;
        }
        self.free -= free;
        self.marked -= marked;
        Some(Purse { free, marked })
    }
}

/// Выплата, на которую в фонде университета пока не хватило денег.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Debt {
    pub student: String,
    pub amount: u64,
    pub reason: String,
}

#[derive(Debug, Clone)]
pub struct HistoryEntry {
    /// Положительное — поступление, отрицательное — списание, в тенге.
    pub amount: i64,
    pub description: String,
    pub at: Option<Location>,
    pub marked: bool,
}

/// Не хватает денег: сколько есть всего и сколько из них можно потратить здесь.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shortage {
    pub available: u64,
    pub total: u64,
    pub need: u64,
}

impl std::fmt::Display for Shortage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.available < self.total {
            write!(
                f,
                "для этой операции доступно {} из {} (остальное маркировано), нужно {}",
                tenge(self.available),
                tenge(self.total),
                tenge(self.need)
            )
        } else {
            write!(f, "недостаточно денег: на счёте {}, нужно {}", tenge(self.available), tenge(self.need))
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Ledger {
    pub accounts: BTreeMap<String, Purse>,
    /// Выпущено и погашено за всё время.
    pub issued: u64,
    pub redeemed: u64,
    /// Номер последнего выпуска: каждый выпуск записывается один раз.
    pub issue_serial: u64,
    pub debts: Vec<Debt>,
    pub history: BTreeMap<String, Vec<HistoryEntry>>,
}

impl Ledger {
    pub fn purse(&self, account: &str) -> Purse {
        self.accounts.get(account).copied().unwrap_or_default()
    }

    pub fn balance(&self, account: &str) -> u64 {
        self.purse(account).total()
    }

    pub fn sum(&self) -> u64 {
        self.accounts.values().map(|p| p.total()).sum()
    }

    pub fn note(&mut self, account: &str, amount: i64, description: impl Into<String>, marked: bool, at: Option<Location>) {
        self.history.entry(account.to_owned()).or_default().push(HistoryEntry {
            amount,
            description: description.into(),
            at,
            marked,
        });
    }

    pub fn credit(&mut self, account: &str, money: Purse) {
        self.accounts.entry(account.to_owned()).or_default().add(money);
    }

    /// Сколько из этого счёта можно потратить: с маркированными или без.
    pub fn check(&self, account: &str, amount: u64, marked_allowed: bool) -> Result<(), Shortage> {
        let p = self.purse(account);
        let available = if marked_allowed { p.total() } else { p.free };
        if available < amount {
            return Err(Shortage {
                available,
                total: p.total(),
                need: amount,
            });
        }
        Ok(())
    }

    pub fn withdraw(&mut self, account: &str, amount: u64, marked_allowed: bool) -> Result<Purse, Shortage> {
        self.check(account, amount, marked_allowed)?;
        Ok(self
            .accounts
            .entry(account.to_owned())
            .or_default()
            .take(amount, marked_allowed)
            .expect("остаток проверен выше"))
    }

    /// Платёж между счетами. Получатель получает обычные тенге: маршрут пройден.
    pub fn pay(&mut self, from: &str, to: &str, amount: u64, marked_allowed: bool) -> Result<(), Shortage> {
        self.withdraw(from, amount, marked_allowed)?;
        self.credit(to, Purse::free(amount));
        Ok(())
    }

    /// Выплата за учёбу: маркированные тенге из фонда университета.
    /// Не хватает денег — выплата ждёт пополнения, а оценка уже стоит.
    pub fn reward(&mut self, student: &str, amount: u64, reason: &str, at: Option<Location>) {
        if amount == 0 {
            return;
        }
        // Сначала старые долги: новая выплата не должна их обгонять.
        if self.debts.is_empty() && self.withdraw(UNIVERSITY, amount, true).is_ok() {
            self.credit(student, Purse::marked(amount));
            self.note(student, amount as i64, reason, true, at);
        } else {
            self.debts.push(Debt {
                student: student.to_owned(),
                amount,
                reason: reason.to_owned(),
            });
            self.note(student, 0, format!("{reason} — {} ждут пополнения фонда", tenge(amount)), true, at);
        }
    }

    /// Гасит долги по порядку, пока в фонде есть деньги.
    pub fn settle_debts(&mut self, at: Option<Location>) {
        while let Some(debt) = self.debts.first().cloned() {
            if self.withdraw(UNIVERSITY, debt.amount, true).is_err() {
                break;
            }
            self.debts.remove(0);
            self.credit(&debt.student, Purse::marked(debt.amount));
            self.note(&debt.student, debt.amount as i64, debt.reason, true, at);
        }
    }

    /// Возврат в фонд при понижении оценки: не больше того, что осталось.
    /// Сначала уменьшаются ещё не выплаченные суммы.
    pub fn claw_back(&mut self, student: &str, amount: u64) -> u64 {
        let mut left = amount;
        for d in self.debts.iter_mut().filter(|d| d.student == student) {
            let cut = left.min(d.amount);
            d.amount -= cut;
            left -= cut;
        }
        self.debts.retain(|d| d.amount > 0);
        let take = left.min(self.balance(student));
        if take > 0 && self.pay(student, UNIVERSITY, take, true).is_err() {
            return 0;
        }
        take
    }

    pub fn issue(&mut self, amount: u64, basis: &str, at: Option<Location>) {
        self.issued += amount;
        self.issue_serial += 1;
        self.credit(UNIVERSITY, Purse::free(amount));
        self.note(UNIVERSITY, amount as i64, format!("Выпуск №{}: {basis}", self.issue_serial), false, at);
        self.settle_debts(at);
    }

    /// Переносит счёт, историю и долги на новый ключ.
    pub fn migrate(&mut self, old: &str, new: &str) {
        if let Some(p) = self.accounts.remove(old) {
            self.credit(new, p);
        }
        if let Some(h) = self.history.remove(old) {
            self.history.entry(new.to_owned()).or_default().extend(h);
        }
        for d in self.debts.iter_mut().filter(|d| d.student == old) {
            d.student = new.to_owned();
        }
    }
}

/// Может ли `key` распоряжаться счётом `account`: своим — владелец,
/// счётом организации — её роль.
pub fn controls(config: &ChainConfig, key: &str, account: &str) -> bool {
    match institution(account) {
        Some((role, _)) => config.has_role(key, role),
        None => key == account,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marked_money_is_spent_first_but_only_on_route() {
        let mut p = Purse { free: 100, marked: 50 };
        assert_eq!(p.take(70, true), Some(Purse { free: 20, marked: 50 }));
        let mut p = Purse { free: 10, marked: 50 };
        assert_eq!(p.take(20, false), None);
        assert_eq!(p, Purse { free: 10, marked: 50 });
    }

    #[test]
    fn rewards_wait_for_the_fund_and_are_paid_in_order() {
        let mut l = Ledger::default();
        l.reward("a", 30, "Атт 1", None);
        l.reward("b", 5, "Пара", None);
        assert_eq!((l.balance("a"), l.debts.len()), (0, 2));
        l.issue(32, "п/п 1", None); // хватает только на первый долг
        assert_eq!((l.purse("a").marked, l.balance("b"), l.debts.len()), (30, 0, 1));
        l.issue(10, "п/п 2", None);
        assert_eq!((l.balance("b"), l.debts.len()), (5, 0));
        assert_eq!(l.sum(), l.issued);
    }

    #[test]
    fn claw_back_cuts_debt_first_and_never_goes_below_zero() {
        let mut l = Ledger::default();
        l.reward("a", 30, "Атт 1", None);
        assert_eq!(l.claw_back("a", 10), 0);
        l.issue(20, "п/п", None);
        assert_eq!(l.balance("a"), 20);
        assert_eq!(l.claw_back("a", 50), 20);
        assert_eq!((l.balance("a"), l.balance(UNIVERSITY), l.sum()), (0, 20, l.issued));
    }
}
