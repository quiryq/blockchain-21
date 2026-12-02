//! Открытые пары: меняющийся код для QR и список отметившихся.
//! Всё это живёт только в памяти узла преподавателя. В цепочку пара
//! попадает целиком, когда преподаватель её закрывает.

use std::collections::BTreeMap;

use rand::Rng;
use thiserror::Error;

use crate::time::date_of;
use crate::transaction::{AttendanceEntry, Mark, TxPayload};

/// Как часто меняется код в QR, секунд.
pub const CODE_PERIOD: u64 = 30;

/// Без похожих символов (0/O, 1/I), чтобы код можно было продиктовать.
const CODE_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const CODE_LEN: usize = 6;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CheckinError {
    #[error("пара не найдена или уже закрыта")]
    LessonNotFound,
    #[error("код устарел: отсканируйте QR-код на экране ещё раз")]
    StaleCode,
    #[error("вы уже отметились на этой паре")]
    AlreadyCheckedIn,
    #[error("этого студента нет в списке")]
    NotInList,
}

#[derive(Debug, Clone)]
pub struct Checkin {
    pub student: String,
    pub mark: Mark,
    pub at: u64,
}

#[derive(Debug, Clone)]
pub struct Lesson {
    pub id: String,
    pub subject: String,
    pub date: String,
    pub opened_at: u64,
    code: String,
    prev_code: Option<String>,
    code_since: u64,
    pub checkins: Vec<Checkin>,
}

impl Lesson {
    pub fn new(subject: &str, now: u64) -> Self {
        let id = format!("l-{:08x}", rand::thread_rng().r#gen::<u32>());
        Lesson {
            id,
            subject: subject.to_owned(),
            date: date_of(now),
            opened_at: now,
            code: random_code(),
            prev_code: None,
            code_since: now,
            checkins: Vec::new(),
        }
    }

    /// Меняет код, если прошло 30 секунд. Предыдущий код остаётся в силе
    /// ещё один период, чтобы тот, кто сканировал на стыке, не получил ошибку.
    /// Если прошло больше двух периодов, старый код уже не действует.
    fn refresh(&mut self, now: u64) {
        let periods = now.saturating_sub(self.code_since) / CODE_PERIOD;
        if periods == 0 {
            return;
        }
        let old = std::mem::replace(&mut self.code, random_code());
        self.prev_code = (periods == 1).then_some(old);
        self.code_since += periods * CODE_PERIOD;
    }

    /// Текущий код и через сколько секунд он сменится.
    pub fn current_code(&mut self, now: u64) -> (String, u64) {
        self.refresh(now);
        let left = (self.code_since + CODE_PERIOD).saturating_sub(now);
        (self.code.clone(), left)
    }

    fn code_is_fresh(&mut self, code: &str, now: u64) -> bool {
        self.refresh(now);
        self.code == code || self.prev_code.as_deref() == Some(code)
    }

    fn contains(&self, student: &str) -> bool {
        self.checkins.iter().any(|c| c.student == student)
    }

    /// Отметка студента по QR. Подпись и регистрацию проверяет вызывающий.
    pub fn checkin(&mut self, student: &str, code: &str, signature: &str, now: u64) -> Result<(), CheckinError> {
        if !self.code_is_fresh(code, now) {
            return Err(CheckinError::StaleCode);
        }
        if self.contains(student) {
            return Err(CheckinError::AlreadyCheckedIn);
        }
        self.checkins.push(Checkin {
            student: student.to_owned(),
            mark: Mark::Signed {
                code: code.to_owned(),
                signature: signature.to_owned(),
            },
            at: now,
        });
        Ok(())
    }

    /// Ручная отметка преподавателем (например, у студента сел телефон).
    pub fn add_manual(&mut self, student: &str, now: u64) -> Result<(), CheckinError> {
        if self.contains(student) {
            return Err(CheckinError::AlreadyCheckedIn);
        }
        self.checkins.push(Checkin {
            student: student.to_owned(),
            mark: Mark::Manual,
            at: now,
        });
        Ok(())
    }

    pub fn remove(&mut self, student: &str) -> Result<(), CheckinError> {
        let before = self.checkins.len();
        self.checkins.retain(|c| c.student != student);
        if self.checkins.len() == before {
            return Err(CheckinError::NotInList);
        }
        Ok(())
    }

    /// Транзакция `Attendance` со всеми отметками (подписывает её узел).
    pub fn to_payload(&self) -> TxPayload {
        TxPayload::Attendance {
            lesson_id: self.id.clone(),
            subject: self.subject.clone(),
            date: self.date.clone(),
            entries: self
                .checkins
                .iter()
                .map(|c| AttendanceEntry {
                    student: c.student.clone(),
                    mark: c.mark.clone(),
                })
                .collect(),
        }
    }
}

/// Открытые пары по `lesson_id`.
#[derive(Debug, Default)]
pub struct Lessons {
    pub open: BTreeMap<String, Lesson>,
}

impl Lessons {
    pub fn get_mut(&mut self, id: &str) -> Result<&mut Lesson, CheckinError> {
        self.open.get_mut(id).ok_or(CheckinError::LessonNotFound)
    }
}

fn random_code() -> String {
    let mut rng = rand::thread_rng();
    (0..CODE_LEN)
        .map(|_| CODE_ALPHABET[rng.gen_range(0..CODE_ALPHABET.len())] as char)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: u64 = 1_800_000_000;

    #[test]
    fn current_and_previous_codes_are_accepted() {
        let mut lesson = Lesson::new("math", T0);
        let (first, left) = lesson.current_code(T0);
        assert_eq!(left, CODE_PERIOD);
        // Через 30 с код сменился, но старый ещё действует.
        let (second, _) = lesson.current_code(T0 + CODE_PERIOD);
        assert_ne!(first, second);
        assert!(lesson.code_is_fresh(&first, T0 + CODE_PERIOD + 5));
        assert!(lesson.code_is_fresh(&second, T0 + CODE_PERIOD + 5));
        // Ещё через 30 с первый код уже не принимается.
        assert!(!lesson.code_is_fresh(&first, T0 + 2 * CODE_PERIOD));
        assert!(lesson.code_is_fresh(&second, T0 + 2 * CODE_PERIOD));
    }

    #[test]
    fn code_from_a_minute_ago_is_rejected() {
        let mut lesson = Lesson::new("math", T0);
        let (old, _) = lesson.current_code(T0);
        assert_eq!(
            lesson.checkin("s", &old, "sig", T0 + 2 * CODE_PERIOD + 1),
            Err(CheckinError::StaleCode)
        );
        // После долгой паузы не действует и «предыдущий» код.
        let mut lesson = Lesson::new("math", T0);
        let (old, _) = lesson.current_code(T0);
        lesson.refresh(T0 + 5 * CODE_PERIOD);
        assert!(!lesson.code_is_fresh(&old, T0 + 5 * CODE_PERIOD));
    }

    #[test]
    fn student_checks_in_once() {
        let mut lesson = Lesson::new("math", T0);
        let (code, _) = lesson.current_code(T0);
        assert_eq!(lesson.checkin("s", &code, "sig", T0 + 1), Ok(()));
        assert_eq!(lesson.checkin("s", &code, "sig", T0 + 2), Err(CheckinError::AlreadyCheckedIn));
        assert_eq!(lesson.add_manual("s", T0 + 3), Err(CheckinError::AlreadyCheckedIn));
    }

    #[test]
    fn manual_add_and_remove() {
        let mut lesson = Lesson::new("math", T0);
        lesson.add_manual("a", T0).unwrap();
        lesson.add_manual("b", T0).unwrap();
        lesson.remove("a").unwrap();
        assert_eq!(lesson.remove("a"), Err(CheckinError::NotInList));
        let TxPayload::Attendance { entries, .. } = lesson.to_payload() else {
            panic!("ожидалась Attendance")
        };
        assert_eq!(entries, vec![AttendanceEntry { student: "b".into(), mark: Mark::Manual }]);
    }
}
