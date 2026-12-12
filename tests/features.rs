//! Тесты новых правил: парковка, предметы преподавателя, бонус за серию
//! посещений, хеш профиля в цепочке, транскрипт и совместимость со старыми
//! `genesis.json` и `shop.json`.

mod common;

use common::*;
use unicoin::chain::Blockchain;
use unicoin::config::{Shop, Subject, Teacher};
use unicoin::keys::KeyPair;
use unicoin::storage::StudentInfo;
use unicoin::transaction::{SemesterPart, Transaction, TxPayload};
use unicoin::transcript::{self, PastCourse, Profile};
use unicoin::validation::{TxError, validate_tx};
use unicoin::{STREAK_BONUS, STREAK_LENGTH};

fn check(net: &Net, chain: &Blockchain, tx: &Transaction) -> Result<(), TxError> {
    validate_tx(tx, chain.state(), &net.config)
}

fn balance(chain: &Blockchain, student: &KeyPair) -> u64 {
    chain.state().student(&student.public_key()).map_or(0, |s| s.balance)
}

// ---------- парковка ----------

#[test]
fn parking_burns_hours_times_tariff() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let mut chain = net.with_coins(&s, 50);
    let tx = parking(&s, 2, 20, 1);
    assert_eq!(check(&net, &chain, &tx), Ok(()));
    net.commit(&mut chain, vec![tx.clone()]);
    assert_eq!(balance(&chain, &s), 30);
    let p = &chain.state().parkings[0];
    assert_eq!((p.id.as_str(), p.hours, p.price), (tx.id().as_str(), 2, 20));
}

#[test]
fn parking_with_wrong_hours_or_price_is_rejected() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let chain = net.with_coins(&s, 100);
    assert_eq!(
        check(&net, &chain, &parking(&s, 3, 30, 1)),
        Err(TxError::InvalidParkingHours { got: 3, allowed: "1, 2, 4".into() })
    );
    assert_eq!(
        check(&net, &chain, &parking(&s, 4, 10, 1)),
        Err(TxError::PriceMismatch { expected: 40, got: 10 })
    );
}

#[test]
fn parking_without_enough_coins_is_rejected() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let chain = net.with_coins(&s, 15);
    assert_eq!(
        check(&net, &chain, &parking(&s, 2, 20, 1)),
        Err(TxError::InsufficientFunds { balance: 15, price: 20 })
    );
}

#[test]
fn parking_by_non_student_is_rejected() {
    let net = Net::new();
    let stranger = KeyPair::generate("x");
    assert_eq!(check(&net, &net.chain(), &parking(&stranger, 1, 10, 1)), Err(TxError::NotStudent));
}

#[test]
fn parking_and_purchases_share_numbering() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let mut chain = net.with_coins(&s, 100);
    net.commit(&mut chain, vec![purchase(&s, "coffee", 20, 1), parking(&s, 1, 10, 2)]);
    // Повтор оплаты парковки с тем же номером не спишет монеты второй раз.
    assert_eq!(
        check(&net, &chain, &parking(&s, 1, 10, 2)),
        Err(TxError::InvalidNonce { expected: 3, got: 2 })
    );
    assert_eq!(check(&net, &chain, &purchase(&s, "tea", 15, 3)), Ok(()));
    assert_eq!(balance(&chain, &s), 70);
}

#[test]
fn parking_tariff_comes_from_shop() {
    let mut shop = Shop::default_catalog();
    shop.parking = Some(unicoin::config::ParkingTariff { price_per_hour: 7, hours: vec![3] });
    let net = Net::with_shop(shop);
    let s = KeyPair::generate("s");
    let chain = net.with_coins(&s, 50);
    assert_eq!(check(&net, &chain, &parking(&s, 3, 21, 1)), Ok(()));
}

// ---------- предметы преподавателя ----------

#[test]
fn teacher_grades_only_own_subjects() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let chain = net.with_students(&[&s]);
    let grade = |key: &KeyPair, subject: &str| {
        Transaction::signed(
            TxPayload::Grade { student: s.public_key(), subject: subject.into(), part: SemesterPart::Att1, points: 20 },
            key,
        )
    };
    assert_eq!(check(&net, &chain, &grade(&net.prog_teacher, "prog")), Ok(()));
    assert_eq!(
        check(&net, &chain, &grade(&net.prog_teacher, "math")),
        Err(TxError::NotTeacherOfSubject("Математика".into()))
    );
    // Преподаватель без списка предметов ведёт все (так читаются старые genesis.json).
    assert_eq!(check(&net, &chain, &grade(&net.teacher, "math")), Ok(()));
}

#[test]
fn teacher_records_attendance_only_for_own_subjects() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let chain = net.with_students(&[&s]);
    let tx = |subject: &str| {
        Transaction::signed(
            TxPayload::Attendance {
                lesson_id: "l-1".into(),
                subject: subject.into(),
                date: "2026-11-28".into(),
                entries: vec![manual_mark(&s)],
            },
            &net.prog_teacher,
        )
    };
    assert_eq!(check(&net, &chain, &tx("prog")), Ok(()));
    assert_eq!(check(&net, &chain, &tx("math")), Err(TxError::NotTeacherOfSubject("Математика".into())));
}

#[test]
fn genesis_rejects_teacher_with_unknown_subject() {
    let net = Net::new();
    let mut genesis = net.config.genesis.clone();
    genesis.teachers[1].subjects.push("history".into());
    assert!(unicoin::config::ChainConfig::new(genesis, Shop::default_catalog()).is_err());
}

// ---------- бонус за серию посещений ----------

#[test]
fn streak_of_lessons_gives_bonus() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let mut chain = net.with_students(&[&s]);
    for i in 1..=STREAK_LENGTH {
        net.commit(&mut chain, vec![lesson(&net, &format!("l-{i}"), "math", &[&s])]);
    }
    let reward = 2 * u64::from(STREAK_LENGTH);
    assert_eq!(balance(&chain, &s), reward + STREAK_BONUS);
    let history = &chain.state().student(&s.public_key()).unwrap().history;
    assert!(history.last().unwrap().description.starts_with("Бонус"));
}

#[test]
fn missed_lesson_resets_streak() {
    let net = Net::new();
    let (a, b) = (KeyPair::generate("a"), KeyPair::generate("b"));
    let mut chain = net.with_students(&[&a, &b]);
    net.commit(&mut chain, vec![lesson(&net, "l-1", "math", &[&a, &b])]);
    net.commit(&mut chain, vec![lesson(&net, "l-2", "math", &[&b])]); // a пропустил
    net.commit(&mut chain, vec![lesson(&net, "l-3", "math", &[&a, &b])]);
    assert_eq!(balance(&chain, &a), 4); // без бонуса
    assert_eq!(balance(&chain, &b), 6 + STREAK_BONUS);
}

#[test]
fn streak_is_counted_per_subject() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let mut chain = net.with_students(&[&s]);
    net.commit(&mut chain, vec![lesson(&net, "l-1", "math", &[&s])]);
    net.commit(&mut chain, vec![lesson(&net, "l-2", "prog", &[&s])]);
    net.commit(&mut chain, vec![lesson(&net, "l-3", "math", &[&s])]);
    assert_eq!(balance(&chain, &s), 6);
}

// ---------- профиль: хеш в цепочке ----------

fn anchor_v(net: &Net, student: &KeyPair, hash: &str, version: u64) -> Transaction {
    net.teacher_tx(TxPayload::ProfileAnchor { student: student.public_key(), profile_hash: hash.into(), version })
}

fn anchor(net: &Net, student: &KeyPair, hash: &str) -> Transaction {
    anchor_v(net, student, hash, 1)
}

#[test]
fn teacher_anchors_profile_hash() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let mut chain = net.with_students(&[&s]);
    let tx = anchor(&net, &s, &"ab".repeat(32));
    assert_eq!(check(&net, &chain, &tx), Ok(()));
    net.commit(&mut chain, vec![tx]);
    let a = chain.state().student(&s.public_key()).unwrap().profile_anchor.clone().unwrap();
    assert_eq!(a.hash, "ab".repeat(32));
    assert!(a.at.is_some());
}

#[test]
fn profile_anchor_rules() {
    let net = Net::new();
    let (s, stranger) = (KeyPair::generate("s"), KeyPair::generate("x"));
    let chain = net.with_students(&[&s]);
    let by_student = Transaction::signed(
        TxPayload::ProfileAnchor { student: s.public_key(), profile_hash: "ab".repeat(32), version: 1 },
        &s,
    );
    assert_eq!(check(&net, &chain, &by_student), Err(TxError::NotTeacher { kind: "ProfileAnchor" }));
    assert_eq!(check(&net, &chain, &anchor(&net, &s, "xyz")), Err(TxError::InvalidField("profile_hash")));
    assert!(matches!(
        check(&net, &chain, &anchor(&net, &stranger, &"ab".repeat(32))),
        Err(TxError::UnknownStudent(_))
    ));
}

#[test]
fn profile_anchor_cannot_be_replayed() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let mut chain = net.with_students(&[&s]);
    let v1 = anchor_v(&net, &s, &"aa".repeat(32), 1);
    net.commit(&mut chain, vec![v1.clone()]);
    // Та же транскакция второй раз (из очереди другого узла или нарочно) отклоняется.
    assert_eq!(check(&net, &chain, &v1), Err(TxError::InvalidProfileVersion { expected: 2, got: 1 }));
    net.commit(&mut chain, vec![anchor_v(&net, &s, &"bb".repeat(32), 2)]);
    // Откатить профиль к старому хешу повтором старой записи нельзя.
    assert_eq!(check(&net, &chain, &v1), Err(TxError::InvalidProfileVersion { expected: 3, got: 1 }));
    let a = chain.state().student(&s.public_key()).unwrap().profile_anchor.clone().unwrap();
    assert_eq!((a.hash, a.version), ("bb".repeat(32), 2));
    // Дважды в одной очереди — в блок попадает одна.
    let v3 = anchor_v(&net, &s, &"cc".repeat(32), 3);
    assert_eq!(chain.split_queue(vec![v3.clone(), v3]).0.len(), 1);
}

// ---------- транскрипт ----------

fn info_with_past() -> StudentInfo {
    StudentInfo {
        name: "Анна Смирнова".into(),
        student_id: "2023-001".into(),
        requested_at: 0,
        profile: Profile {
            group: "IS-23".into(),
            ent: Some(118),
            past: vec![
                PastCourse { semester: "2025 осень".into(), subject: "Calculus 1".into(), credits: 5, points: 96 },
                PastCourse { semester: "2025 осень".into(), subject: "Physics".into(), credits: 5, points: 71 },
            ],
        },
    }
}

#[test]
fn transcript_combines_past_semesters_and_chain_grades() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let mut chain = net.with_students(&[&s]);
    net.commit(
        &mut chain,
        vec![
            net.grade(&s, "math", SemesterPart::Att1, 27),
            net.grade(&s, "math", SemesterPart::Att2, 24),
            net.grade(&s, "math", SemesterPart::Final, 35),
            net.grade(&s, "prog", SemesterPart::Att1, 20),
        ],
    );
    let info = info_with_past();
    let t = transcript::build(&s.public_key(), Some(&info), chain.state(), &net.config);

    // Математика: 86 → B+ (3.33), 5 кредитов; программирование не завершено.
    let math = t.rows.iter().find(|r| r.subject == "Математика").unwrap();
    assert_eq!((math.points, math.letter, math.complete), (86, Some("B+"), true));
    let prog = t.rows.iter().find(|r| r.subject == "Программирование").unwrap();
    assert_eq!((prog.points, prog.letter, prog.complete), (20, None, false));

    // Прошлый семестр: (4.0·5 + 2.33·5) / 10 = 3.165 → 3.17.
    assert_eq!(t.semesters[0].gpa, Some(3.17));
    // Накопленный: (20 + 11.65 + 16.65) / 15 = 3.22.
    assert_eq!((t.credits, t.gpa), (15, Some(3.22)));
    assert_eq!(t.ent, Some(118));
    assert!(t.anchor.is_none());
}

#[test]
fn transcript_detects_profile_changed_outside_chain() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let mut chain = net.with_students(&[&s]);
    let mut info = info_with_past();
    net.commit(&mut chain, vec![anchor(&net, &s, &transcript::profile_hash(&info))]);
    let t = transcript::build(&s.public_key(), Some(&info), chain.state(), &net.config);
    assert!(t.anchor.as_ref().unwrap().matches);

    // Кто-то правит students.json: ЕНТ 118 → 140.
    info.profile.ent = Some(140);
    let tampered = transcript::build(&s.public_key(), Some(&info), chain.state(), &net.config);
    assert!(!tampered.anchor.as_ref().unwrap().matches);
    assert_ne!(tampered.hash, t.hash);
}

#[test]
fn transcript_hash_changes_with_new_grade() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let mut chain = net.with_students(&[&s]);
    let info = info_with_past();
    let before = transcript::build(&s.public_key(), Some(&info), chain.state(), &net.config).hash;
    net.commit(&mut chain, vec![net.grade(&s, "math", SemesterPart::Att1, 10)]);
    let after = transcript::build(&s.public_key(), Some(&info), chain.state(), &net.config).hash;
    assert_ne!(before, after);
    // Тот же транскрипт — тот же хеш.
    assert_eq!(after, transcript::build(&s.public_key(), Some(&info), chain.state(), &net.config).hash);
}

// ---------- совместимость ----------

#[test]
fn defaults_are_not_written_so_old_genesis_keeps_its_hash() {
    let teacher = Teacher { name: "t".into(), public_key: "k".into(), subjects: vec![] };
    assert_eq!(serde_json::to_string(&teacher).unwrap(), r#"{"name":"t","public_key":"k"}"#);
    let subject = Subject { id: "db".into(), name: "DB".into(), credits: 5 };
    assert_eq!(serde_json::to_string(&subject).unwrap(), r#"{"id":"db","name":"DB"}"#);
    let mut shop = Shop::default_catalog();
    shop.parking = None;
    assert!(!serde_json::to_string(&shop).unwrap().contains("parking"));
    // И наоборот: старые файлы читаются с новыми полями по умолчанию.
    let old: Subject = serde_json::from_str(r#"{"id":"db","name":"DB"}"#).unwrap();
    assert_eq!(old.credits, 5);
}
