//! Транскрипт студента: буквенные оценки и GPA по шкале РК.
//!
//! Текущий семестр берётся из цепочки: баллы за Атт 1 + Атт 2 + Финал.
//! Прошлые семестры, баллы ЕНТ и группа — персональные данные, поэтому они
//! хранятся вне цепочки (в `students.json` узла с кабинетами). В цепочку
//! попадает только их хеш (транзакция `ProfileAnchor`): по нему видно,
//! что данные не меняли после того, как преподаватель их подтвердил.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::ENT_MAX;
use crate::config::ChainConfig;
use crate::state::State;
use crate::storage::StudentInfo;
use crate::transaction::SemesterPart;

/// Название текущего семестра в транскрипте.
pub const CURRENT_SEMESTER: &str = "Текущий семестр";

/// Данные студента вне цепочки.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub ent: Option<u32>,
    #[serde(default)]
    pub past: Vec<PastCourse>,
}

/// Предмет прошлого семестра.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PastCourse {
    pub semester: String,
    pub subject: String,
    pub credits: u32,
    pub points: u32,
}

impl Profile {
    pub fn is_empty(&self) -> bool {
        self.group.is_empty() && self.ent.is_none() && self.past.is_empty()
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.group.chars().count() > 40 {
            return Err("группа — до 40 символов".into());
        }
        if self.ent.is_some_and(|e| e > ENT_MAX) {
            return Err(format!("баллы ЕНТ — от 0 до {ENT_MAX}"));
        }
        if self.past.len() > 100 {
            return Err("прошлых предметов — не больше 100".into());
        }
        for (i, c) in self.past.iter().enumerate() {
            let n = i + 1;
            if c.semester.is_empty() || c.semester.chars().count() > 40 {
                return Err(format!("предмет {n}: название семестра — от 1 до 40 символов"));
            }
            if c.subject.is_empty() || c.subject.chars().count() > 80 {
                return Err(format!("предмет {n}: название — от 1 до 80 символов"));
            }
            if !(1..=30).contains(&c.credits) {
                return Err(format!("предмет {n}: кредитов — от 1 до 30"));
            }
            if c.points > 100 {
                return Err(format!("предмет {n}: баллов — от 0 до 100"));
            }
        }
        Ok(())
    }
}

/// Разбирает прошлые семестры из CSV: `семестр;предмет;кредиты;баллы`.
/// Разделитель — `;` или `,`. Пустые строки и строка-заголовок пропускаются.
pub fn parse_past_csv(text: &str) -> Result<Vec<PastCourse>, String> {
    let mut courses = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let line = line.trim().trim_start_matches('\u{feff}');
        if line.is_empty() {
            continue;
        }
        let sep = if line.contains(';') { ';' } else { ',' };
        let fields: Vec<&str> = line.split(sep).map(str::trim).collect();
        let parsed = match fields.as_slice() {
            [semester, subject, credits, points] => credits
                .parse::<u32>()
                .ok()
                .zip(points.parse::<u32>().ok())
                .map(|(credits, points)| PastCourse {
                    semester: (*semester).to_owned(),
                    subject: (*subject).to_owned(),
                    credits,
                    points,
                }),
            _ => None,
        };
        match parsed {
            Some(course) => courses.push(course),
            // Первая строка с текстом вместо чисел — заголовок таблицы.
            None if courses.is_empty() && i == 0 => continue,
            None => {
                return Err(format!(
                    "строка {}: ожидается «семестр;предмет;кредиты;баллы», например «2025 осень;Calculus 1;5;87»",
                    i + 1
                ));
            }
        }
    }
    Ok(courses)
}

/// Обратное к [`parse_past_csv`]: для редактирования в кабинете.
pub fn past_to_csv(past: &[PastCourse]) -> String {
    past.iter()
        .map(|c| format!("{};{};{};{}", c.semester, c.subject, c.credits, c.points))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Хеш того, что подтверждается в цепочке: имя, номер студенческого
/// и профиль. Изменится хоть одна буква — хеш не совпадёт с записанным.
pub fn profile_hash(info: &StudentInfo) -> String {
    #[derive(Serialize)]
    struct Anchored<'a> {
        name: &'a str,
        student_id: &'a str,
        profile: &'a Profile,
    }
    let anchored = Anchored {
        name: &info.name,
        student_id: &info.student_id,
        profile: &info.profile,
    };
    let mut h = Sha256::new();
    h.update(b"unicoin-profile|");
    h.update(serde_json::to_vec(&anchored).expect("профиль всегда сериализуется"));
    hex::encode(h.finalize())
}

/// Буквенная оценка и её вес в GPA по шкале РК.
pub fn letter(points: u32) -> (&'static str, f64) {
    match points {
        95.. => ("A", 4.0),
        90..=94 => ("A-", 3.67),
        85..=89 => ("B+", 3.33),
        80..=84 => ("B", 3.0),
        75..=79 => ("B-", 2.67),
        70..=74 => ("C+", 2.33),
        65..=69 => ("C", 2.0),
        60..=64 => ("C-", 1.67),
        55..=59 => ("D+", 1.33),
        50..=54 => ("D", 1.0),
        // FX — предмет не сдан, но его можно пересдать; F — изучать заново.
        25..=49 => ("FX", 0.5),
        _ => ("F", 0.0),
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Row {
    pub semester: String,
    pub subject: String,
    pub credits: u32,
    pub points: u32,
    /// Буква и вес — только у завершённого предмета.
    pub letter: Option<&'static str>,
    pub gpa: Option<f64>,
    /// В текущем семестре предмет завершён, когда стоят все три оценки.
    pub complete: bool,
    pub current: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SemesterSummary {
    pub name: String,
    pub credits: u32,
    pub gpa: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AnchorStatus {
    /// Блок с последней записью хеша (`None` — ещё в очереди).
    pub block: Option<u64>,
    pub timestamp: Option<u64>,
    /// Совпадают ли данные профиля с записанным хешем.
    pub matches: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Transcript {
    pub student: String,
    pub name: String,
    pub student_id: String,
    pub group: String,
    pub ent: Option<u32>,
    pub rows: Vec<Row>,
    pub semesters: Vec<SemesterSummary>,
    /// Накопленный GPA по всем завершённым предметам, с весом по кредитам.
    pub gpa: Option<f64>,
    /// Кредиты завершённых предметов.
    pub credits: u32,
    pub profile_hash: String,
    /// `None` — профиль ещё ни разу не записывали в цепочку.
    pub anchor: Option<AnchorStatus>,
    /// Хеш всего транскрипта: оценки из цепочки + хеш профиля.
    /// Его содержит ссылка для проверки.
    pub hash: String,
}

/// Собирает транскрипт по состоянию цепочки и данным вне её.
pub fn build(key: &str, info: Option<&StudentInfo>, state: &State, config: &ChainConfig) -> Transcript {
    let empty = StudentInfo::default();
    let info = info.unwrap_or(&empty);
    let profile = &info.profile;
    let student = state.student(key);

    let mut rows: Vec<Row> = profile
        .past
        .iter()
        .map(|c| {
            let (l, g) = letter(c.points);
            Row {
                semester: c.semester.clone(),
                subject: c.subject.clone(),
                credits: c.credits,
                points: c.points,
                letter: Some(l),
                gpa: Some(g),
                complete: true,
                current: false,
            }
        })
        .collect();

    let mut grades_for_hash = Vec::new();
    for subject in &config.genesis.subjects {
        let Some(s) = student else { break };
        let parts: Vec<u32> = SemesterPart::ALL
            .iter()
            .filter_map(|p| s.grades.get(&(subject.id.clone(), *p)).copied())
            .collect();
        if parts.is_empty() {
            continue;
        }
        for p in SemesterPart::ALL {
            if let Some(points) = s.grades.get(&(subject.id.clone(), p)) {
                grades_for_hash.push((subject.id.clone(), p.as_str(), *points));
            }
        }
        let points: u32 = parts.iter().sum();
        let complete = parts.len() == SemesterPart::ALL.len();
        let (l, g) = letter(points);
        rows.push(Row {
            semester: CURRENT_SEMESTER.to_owned(),
            subject: subject.name.clone(),
            credits: subject.credits,
            points,
            letter: complete.then_some(l),
            gpa: complete.then_some(g),
            complete,
            current: true,
        });
    }

    // Семестры в порядке первого появления: прошлые как в профиле, текущий в конце.
    let mut names: Vec<&str> = Vec::new();
    for r in &rows {
        if !names.contains(&r.semester.as_str()) {
            names.push(&r.semester);
        }
    }
    let semesters = names
        .iter()
        .map(|name| {
            let (credits, gpa) = weighted_gpa(rows.iter().filter(|r| r.semester == *name));
            SemesterSummary {
                name: (*name).to_owned(),
                credits,
                gpa,
            }
        })
        .collect();
    let (credits, gpa) = weighted_gpa(rows.iter());

    let profile_hash = profile_hash(info);
    let anchor = student.and_then(|s| s.profile_anchor.as_ref()).map(|a| AnchorStatus {
        block: a.at.map(|l| l.block),
        timestamp: a.at.map(|l| l.timestamp),
        matches: a.hash == profile_hash,
    });
    let hash = transcript_hash(key, &profile_hash, &grades_for_hash);

    Transcript {
        student: key.to_owned(),
        name: info.name.clone(),
        student_id: info.student_id.clone(),
        group: profile.group.clone(),
        ent: profile.ent,
        rows,
        semesters,
        gpa,
        credits,
        profile_hash,
        anchor,
        hash,
    }
}

impl Transcript {
    /// Оставляет только семестры, названия которых подходят, и пересчитывает
    /// GPA. Хеш транскрипта не меняется: он описывает исходные данные.
    pub fn keep_semesters(&mut self, keep: impl Fn(&str) -> bool) {
        self.rows.retain(|r| keep(&r.semester));
        self.semesters.retain(|s| keep(&s.name));
        (self.credits, self.gpa) = weighted_gpa(self.rows.iter());
    }
}

/// Кредиты и GPA с весом по кредитам по завершённым предметам.
fn weighted_gpa<'a>(rows: impl Iterator<Item = &'a Row>) -> (u32, Option<f64>) {
    let (mut credits, mut weighted) = (0u32, 0.0f64);
    for r in rows {
        if let Some(g) = r.gpa {
            credits += r.credits;
            weighted += g * f64::from(r.credits);
        }
    }
    let gpa = (credits > 0).then(|| (weighted / f64::from(credits) * 100.0).round() / 100.0);
    (credits, gpa)
}

/// Хеш транскрипта: ключ студента, хеш профиля и все оценки из цепочки.
/// Дробные GPA в хеш не входят: он строится только из исходных чисел.
fn transcript_hash(key: &str, profile_hash: &str, grades: &[(String, &str, u32)]) -> String {
    #[derive(Serialize)]
    struct Input<'a> {
        student: &'a str,
        profile_hash: &'a str,
        grades: &'a [(String, &'a str, u32)],
    }
    let input = Input {
        student: key,
        profile_hash,
        grades,
    };
    let mut h = Sha256::new();
    h.update(b"unicoin-transcript|");
    h.update(serde_json::to_vec(&input).expect("транскрипт всегда сериализуется"));
    hex::encode(h.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letter_scale_boundaries() {
        let cases = [
            (100, "A"), (95, "A"), (94, "A-"), (90, "A-"), (89, "B+"), (85, "B+"), (84, "B"),
            (80, "B"), (79, "B-"), (75, "B-"), (74, "C+"), (70, "C+"), (69, "C"), (65, "C"),
            (64, "C-"), (60, "C-"), (59, "D+"), (55, "D+"), (54, "D"), (50, "D"), (49, "FX"),
            (25, "FX"), (24, "F"), (0, "F"),
        ];
        for (points, expected) in cases {
            assert_eq!(letter(points).0, expected, "{points}");
        }
        assert_eq!(letter(86).1, 3.33);
    }

    #[test]
    fn csv_is_parsed_with_header_and_both_separators() {
        let text = "Семестр;Предмет;Кредиты;Баллы\n2025 осень;Calculus 1;5;87\n\n2026 весна,Physics,6,72\n";
        let past = parse_past_csv(text).unwrap();
        assert_eq!(past.len(), 2);
        assert_eq!(past[1], PastCourse { semester: "2026 весна".into(), subject: "Physics".into(), credits: 6, points: 72 });
        assert_eq!(parse_past_csv(&past_to_csv(&past)).unwrap(), past);
        assert!(parse_past_csv("2025;Calculus;5;87\nплохая строка").unwrap_err().contains("строка 2"));
    }

    #[test]
    fn profile_validation() {
        let mut p = Profile { ent: Some(141), ..Profile::default() };
        assert!(p.validate().is_err());
        p.ent = Some(120);
        p.past.push(PastCourse { semester: "2025".into(), subject: "X".into(), credits: 5, points: 101 });
        assert!(p.validate().is_err());
        p.past[0].points = 100;
        assert!(p.validate().is_ok());
    }

    #[test]
    fn profile_hash_changes_with_any_field() {
        let mut info = StudentInfo { name: "Анна".into(), student_id: "1".into(), ..StudentInfo::default() };
        let before = profile_hash(&info);
        info.profile.ent = Some(120);
        let after = profile_hash(&info);
        assert_ne!(before, after);
        info.name = "Анна Б".into();
        assert_ne!(profile_hash(&info), after);
    }

    #[test]
    fn weighted_gpa_uses_credits_and_skips_incomplete() {
        let row = |credits, gpa: Option<f64>| Row {
            semester: "s".into(),
            subject: "x".into(),
            credits,
            points: 0,
            letter: None,
            gpa,
            complete: gpa.is_some(),
            current: false,
        };
        let rows = [row(5, Some(4.0)), row(3, Some(2.0)), row(6, None)];
        assert_eq!(weighted_gpa(rows.iter()), (8, Some(3.25)));
        assert_eq!(weighted_gpa([row(6, None)].iter()), (0, None));
    }
}
