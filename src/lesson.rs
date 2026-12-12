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
    #[error("на этой паре нужна геопозиция: разрешите браузеру доступ к ней и отметьтесь ещё раз")]
    LocationRequired,
    #[error("вы далеко от аудитории: {distance} м (допустимо до {allowed} м)")]
    TooFar { distance: u32, allowed: u32 },
}

/// Координаты устройства и их точность в метрах (как отдаёт браузер).
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct GeoPoint {
    pub lat: f64,
    pub lon: f64,
    #[serde(default)]
    pub accuracy: f64,
}

/// Зона пары: центр (обычно ноутбук преподавателя) и радиус.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Geofence {
    pub center: GeoPoint,
    pub radius: f64,
}

/// Точность координат больше этого не учитывается: иначе грубая оценка
/// по сотовым вышкам «дотягивалась» бы до любой точки города.
const MAX_ACCURACY_ALLOWANCE: f64 = 300.0;

impl Geofence {
    /// Сколько метров допускается с учётом погрешности обоих устройств.
    pub fn allowed(&self, point: &GeoPoint) -> f64 {
        self.radius
            + self.center.accuracy.clamp(0.0, MAX_ACCURACY_ALLOWANCE)
            + point.accuracy.clamp(0.0, MAX_ACCURACY_ALLOWANCE)
    }
}

/// Расстояние по поверхности Земли в метрах (формула гаверсинусов).
pub fn distance_m(a: &GeoPoint, b: &GeoPoint) -> f64 {
    let r = 6_371_000.0_f64;
    let (la1, la2) = (a.lat.to_radians(), b.lat.to_radians());
    let dla = (b.lat - a.lat).to_radians();
    let dlo = (b.lon - a.lon).to_radians();
    let h = (dla / 2.0).sin().powi(2) + la1.cos() * la2.cos() * (dlo / 2.0).sin().powi(2);
    2.0 * r * h.sqrt().asin()
}

#[derive(Debug, Clone)]
pub struct Checkin {
    pub student: String,
    pub mark: Mark,
    pub at: u64,
    /// Расстояние до центра зоны, если на паре проверялась геопозиция.
    pub distance: Option<f64>,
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
    /// Если задана, отметиться можно только рядом с аудиторией.
    pub geofence: Option<Geofence>,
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
            geofence: None,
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
    /// Если у пары есть зона, телефон должен прислать координаты внутри неё.
    pub fn checkin(
        &mut self,
        student: &str,
        code: &str,
        signature: &str,
        location: Option<GeoPoint>,
        now: u64,
    ) -> Result<(), CheckinError> {
        if !self.code_is_fresh(code, now) {
            return Err(CheckinError::StaleCode);
        }
        if self.contains(student) {
            return Err(CheckinError::AlreadyCheckedIn);
        }
        let distance = match self.geofence {
            None => None,
            Some(zone) => {
                let point = location.ok_or(CheckinError::LocationRequired)?;
                let distance = distance_m(&zone.center, &point);
                let allowed = zone.allowed(&point);
                if distance > allowed {
                    return Err(CheckinError::TooFar {
                        distance: distance.round() as u32,
                        allowed: allowed.round() as u32,
                    });
                }
                Some(distance)
            }
        };
        self.checkins.push(Checkin {
            student: student.to_owned(),
            mark: Mark::Signed {
                code: code.to_owned(),
                signature: signature.to_owned(),
            },
            at: now,
            distance,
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
            distance: None,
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
            lesson.checkin("s", &old, "sig", None, T0 + 2 * CODE_PERIOD + 1),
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
        assert_eq!(lesson.checkin("s", &code, "sig", None, T0 + 1), Ok(()));
        assert_eq!(lesson.checkin("s", &code, "sig", None, T0 + 2), Err(CheckinError::AlreadyCheckedIn));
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

    // КБТУ, ул. Толе би 59, и точки рядом.
    const KBTU: GeoPoint = GeoPoint { lat: 43.2552, lon: 76.9433, accuracy: 20.0 };

    #[test]
    fn distance_is_reasonable() {
        // ~0.001° широты ≈ 111 м.
        let north = GeoPoint { lat: KBTU.lat + 0.001, ..KBTU };
        let d = distance_m(&KBTU, &north);
        assert!((105.0..118.0).contains(&d), "{d}");
    }

    #[test]
    fn geofence_accepts_near_and_rejects_far() {
        let mut lesson = Lesson::new("math", T0);
        lesson.geofence = Some(Geofence { center: KBTU, radius: 100.0 });
        let (code, _) = lesson.current_code(T0);
        // Без координат на такой паре не отметиться.
        assert_eq!(lesson.checkin("a", &code, "sig", None, T0), Err(CheckinError::LocationRequired));
        // Рядом (≈55 м) — можно, расстояние запоминается.
        let near = GeoPoint { lat: KBTU.lat + 0.0005, ..KBTU };
        assert_eq!(lesson.checkin("a", &code, "sig", Some(near), T0), Ok(()));
        assert!(lesson.checkins[0].distance.unwrap() < 60.0);
        // Другой конец города (≈5 км) — нельзя.
        let far = GeoPoint { lat: KBTU.lat + 0.045, ..KBTU };
        assert!(matches!(
            lesson.checkin("b", &code, "sig", Some(far), T0),
            Err(CheckinError::TooFar { allowed: 140, .. })
        ));
        // Огромная погрешность не растягивает зону до бесконечности.
        let vague = GeoPoint { accuracy: 50_000.0, ..far };
        assert!(matches!(lesson.checkin("b", &code, "sig", Some(vague), T0), Err(CheckinError::TooFar { .. })));
    }
}
