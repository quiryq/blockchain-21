//! Тесты: исправление оценки с двумя подписями, задания и сдачи,
//! перенос на новый телефон, остатки товаров и бейджи.

mod common;

use common::*;
use unicoin::chain::Blockchain;
use unicoin::config::{Shop, ShopItem};
use unicoin::keys::KeyPair;
use unicoin::transaction::{SemesterPart, Transaction, TxPayload, correction_message, submission_message};
use unicoin::validation::{TxError, validate_tx};

fn check(net: &Net, chain: &Blockchain, tx: &Transaction) -> Result<(), TxError> {
    validate_tx(tx, chain.state(), &net.config)
}

fn balance(chain: &Blockchain, student: &KeyPair) -> u64 {
    chain.state().student(&student.public_key()).map_or(0, |s| s.balance)
}

fn grade_of(chain: &Blockchain, student: &KeyPair, subject: &str, part: SemesterPart) -> Option<u32> {
    chain.state().student(&student.public_key())?.grades.get(&(subject.into(), part)).copied()
}

/// Исправление: преподаватель `teacher` подписывает предложение, `signer` — транзакцию.
#[allow(clippy::too_many_arguments)]
fn correction(
    teacher: &KeyPair,
    signer: &KeyPair,
    s: &KeyPair,
    subject: &str,
    old: u32,
    new: u32,
    revision: u32,
    reason: &str,
) -> Transaction {
    let part = SemesterPart::Att1;
    let msg = correction_message(&s.public_key(), subject, part, old, new, revision, reason, &teacher.public_key());
    Transaction::signed(
        TxPayload::GradeCorrection {
            student: s.public_key(),
            subject: subject.into(),
            part,
            old_points: old,
            new_points: new,
            revision,
            reason: reason.into(),
            teacher: teacher.public_key(),
            teacher_signature: teacher.sign(msg.as_bytes()),
        },
        signer,
    )
}

/// Студент с Атт 1 = 27 по математике (27 монет).
fn graded(net: &Net) -> (Blockchain, KeyPair) {
    let s = KeyPair::generate("s");
    let mut chain = net.with_students(&[&s]);
    net.commit(&mut chain, vec![net.grade(&s, "math", SemesterPart::Att1, 27)]);
    (chain, s)
}

// ---------- исправление оценки ----------

#[test]
fn correction_with_two_signatures_changes_grade_and_coins() {
    let net = Net::new();
    let (mut chain, s) = graded(&net);
    let tx = correction(&net.teacher, &net.dean, &s, "math", 27, 29, 1, "апелляция");
    assert_eq!(check(&net, &chain, &tx), Ok(()));
    net.commit(&mut chain, vec![tx]);
    assert_eq!(grade_of(&chain, &s, "math", SemesterPart::Att1), Some(29));
    assert_eq!(balance(&chain, &s), 29);
    let c = &chain.state().corrections[0];
    assert_eq!((c.old_points, c.new_points, c.reason.as_str()), (27, 29, "апелляция"));
    assert_eq!(c.dean, net.dean.public_key());
}

#[test]
fn lowering_grade_takes_coins_back_but_not_below_zero() {
    let net = Net::new();
    let (mut chain, s) = graded(&net);
    net.commit(&mut chain, vec![purchase(&s, "coffee", 20, 1)]); // осталось 7
    net.commit(&mut chain, vec![correction(&net.teacher, &net.dean, &s, "math", 27, 10, 1, "ошибка ввода")]);
    assert_eq!(grade_of(&chain, &s, "math", SemesterPart::Att1), Some(10));
    assert_eq!(balance(&chain, &s), 0);
}

#[test]
fn correction_needs_dean_signature() {
    let net = Net::new();
    let (chain, s) = graded(&net);
    // Преподаватель один, без деканата.
    let tx = correction(&net.teacher, &net.teacher, &s, "math", 27, 29, 1, "апелляция");
    assert_eq!(check(&net, &chain, &tx), Err(TxError::NotDean { kind: "GradeCorrection" }));
    // Валидатор тоже не может.
    let tx = correction(&net.teacher, &net.validators[0], &s, "math", 27, 29, 1, "апелляция");
    assert_eq!(check(&net, &chain, &tx), Err(TxError::NotDean { kind: "GradeCorrection" }));
}

#[test]
fn correction_needs_valid_teacher_signature_of_that_subject() {
    let net = Net::new();
    let (chain, s) = graded(&net);
    // Деканат подделывает подпись преподавателя своим ключом.
    let mut tx = correction(&net.dean, &net.dean, &s, "math", 27, 29, 1, "апелляция");
    if let TxPayload::GradeCorrection { teacher, .. } = &mut tx.payload {
        *teacher = net.teacher.public_key();
    }
    let tx = Transaction::signed(tx.payload, &net.dean);
    assert_eq!(check(&net, &chain, &tx), Err(TxError::InvalidTeacherSignature));
    // Преподаватель другого предмета.
    let tx = correction(&net.prog_teacher, &net.dean, &s, "math", 27, 29, 1, "апелляция");
    assert_eq!(check(&net, &chain, &tx), Err(TxError::NotTeacherOfSubject("Математика".into())));
}

#[test]
fn correction_field_rules() {
    let net = Net::new();
    let (chain, s) = graded(&net);
    let c = |old, new, rev, reason: &str| correction(&net.teacher, &net.dean, &s, "math", old, new, rev, reason);
    assert_eq!(check(&net, &chain, &c(20, 29, 1, "x")), Err(TxError::StaleCorrection { current: 27 }));
    assert_eq!(check(&net, &chain, &c(27, 27, 1, "x")), Err(TxError::GradeUnchanged));
    assert!(matches!(check(&net, &chain, &c(27, 45, 1, "x")), Err(TxError::PointsOutOfRange { .. })));
    assert_eq!(check(&net, &chain, &c(27, 29, 1, "  ")), Err(TxError::InvalidReason));
    assert_eq!(check(&net, &chain, &c(27, 29, 2, "x")), Err(TxError::InvalidRevision { expected: 1, got: 2 }));
    // Исправлять неподставленную оценку нельзя.
    let unset = correction(&net.teacher, &net.dean, &s, "prog", 0, 10, 1, "x");
    assert!(matches!(check(&net, &chain, &unset), Err(TxError::GradeNotSet { .. })));
}

#[test]
fn correction_cannot_be_replayed() {
    let net = Net::new();
    let (mut chain, s) = graded(&net);
    let first = correction(&net.teacher, &net.dean, &s, "math", 27, 29, 1, "апелляция");
    net.commit(&mut chain, vec![first.clone()]);
    net.commit(&mut chain, vec![correction(&net.teacher, &net.dean, &s, "math", 29, 27, 2, "вернули")]);
    // Оценка снова 27, но старое исправление повторить нельзя: номер уже использован.
    assert_eq!(check(&net, &chain, &first), Err(TxError::InvalidRevision { expected: 3, got: 1 }));
}

// ---------- задания и сдачи ----------

fn assignment(net: &Net, teacher: &KeyPair, id: &str, subject: &str, deadline: u64) -> Transaction {
    let _ = net;
    Transaction::signed(
        TxPayload::Assignment { id: id.into(), subject: subject.into(), title: "Лабораторная 1".into(), deadline },
        teacher,
    )
}

fn submit(student: &KeyPair, assignment: &str, hash: &str) -> Transaction {
    let signer = student.public_key();
    let signature = student.sign(submission_message(assignment, hash, &signer).as_bytes());
    Transaction {
        payload: TxPayload::Submission { assignment: assignment.into(), file_hash: hash.into() },
        signer,
        signature,
    }
}

#[test]
fn assignment_rules() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let mut chain = net.with_students(&[&s]);
    let a = assignment(&net, &net.teacher, "a-1", "math", NOW + 3600);
    assert_eq!(check(&net, &chain, &a), Ok(()));
    net.commit(&mut chain, vec![a.clone()]);
    assert_eq!(check(&net, &chain, &a), Err(TxError::DuplicateAssignment("a-1".into())));
    assert_eq!(
        check(&net, &chain, &assignment(&net, &net.prog_teacher, "a-2", "math", NOW)),
        Err(TxError::NotTeacherOfSubject("Математика".into()))
    );
    assert_eq!(
        check(&net, &chain, &assignment(&net, &s, "a-3", "math", NOW)),
        Err(TxError::NotTeacher { kind: "Assignment" })
    );
    let empty = Transaction::signed(
        TxPayload::Assignment { id: "a-4".into(), subject: "math".into(), title: " ".into(), deadline: NOW },
        &net.teacher,
    );
    assert_eq!(check(&net, &chain, &empty), Err(TxError::InvalidTitle));
}

#[test]
fn submission_is_timestamped_by_block() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let mut chain = net.with_students(&[&s]);
    // Блоки в тестах — в первых слотах после START: дедлайн «далеко» и «уже прошёл».
    net.commit(
        &mut chain,
        vec![assignment(&net, &net.teacher, "a-ok", "math", START + 3600), assignment(&net, &net.teacher, "a-late", "math", START)],
    );
    let h1 = "11".repeat(32);
    net.commit(&mut chain, vec![submit(&s, "a-ok", &h1), submit(&s, "a-late", &h1)]);
    let st = chain.state();
    let on_time: Vec<_> = st
        .submissions
        .iter()
        .map(|x| x.on_time(st.assignments[&x.assignment].deadline))
        .collect();
    assert_eq!(on_time, vec![Some(true), Some(false)]);
    assert!(st.student(&s.public_key()).unwrap().badges.contains_key("on-time"));
}

#[test]
fn submission_rules() {
    let net = Net::new();
    let (s, stranger) = (KeyPair::generate("s"), KeyPair::generate("x"));
    let mut chain = net.with_students(&[&s]);
    net.commit(&mut chain, vec![assignment(&net, &net.teacher, "a-1", "math", START + 3600)]);
    let h = "ab".repeat(32);
    net.commit(&mut chain, vec![submit(&s, "a-1", &h)]);
    assert_eq!(check(&net, &chain, &submit(&s, "a-1", &h)), Err(TxError::DuplicateSubmission));
    // Новая версия файла — можно, у неё своё время.
    assert_eq!(check(&net, &chain, &submit(&s, "a-1", &"cd".repeat(32))), Ok(()));
    assert_eq!(check(&net, &chain, &submit(&s, "a-9", &h)), Err(TxError::UnknownAssignment("a-9".into())));
    assert_eq!(check(&net, &chain, &submit(&s, "a-1", "xyz")), Err(TxError::InvalidField("file_hash")));
    assert_eq!(check(&net, &chain, &submit(&stranger, "a-1", &h)), Err(TxError::NotStudent));
}

// ---------- перенос на новый телефон ----------

fn migrate(signer: &KeyPair, old: &KeyPair, new: &KeyPair) -> Transaction {
    Transaction::signed(TxPayload::MigrateStudent { old: old.public_key(), new: new.public_key() }, signer)
}

#[test]
fn migration_moves_everything_and_disables_old_key() {
    let net = Net::new();
    let (old, new) = (KeyPair::generate("old"), KeyPair::generate("new"));
    let mut chain = net.with_coins(&old, 50);
    net.commit(&mut chain, vec![purchase(&old, "coffee", 20, 1)]);
    let tx = migrate(&net.teacher, &old, &new);
    assert_eq!(check(&net, &chain, &tx), Ok(()));
    net.commit(&mut chain, vec![tx]);

    assert_eq!(balance(&chain, &new), 30);
    assert_eq!(grade_of(&chain, &new, "math", SemesterPart::Att1), Some(30));
    assert!(!chain.state().is_registered(&old.public_key()));
    assert_eq!(chain.state().orders[0].student, new.public_key());
    assert!(chain.state().corrections.iter().all(|c| c.student != old.public_key()));
    // Номер покупки продолжается.
    assert_eq!(check(&net, &chain, &purchase(&new, "tea", 15, 2)), Ok(()));
    // Старым ключом больше ничего нельзя, и зарегистрировать его заново тоже.
    assert_eq!(check(&net, &chain, &purchase(&old, "tea", 15, 2)), Err(TxError::NotStudent));
    assert_eq!(check(&net, &chain, &net.register(&old)), Err(TxError::KeyMigrated));
}

#[test]
fn migration_rules() {
    let net = Net::new();
    let (a, b, fresh) = (KeyPair::generate("a"), KeyPair::generate("b"), KeyPair::generate("f"));
    let chain = net.with_students(&[&a, &b]);
    assert_eq!(check(&net, &chain, &migrate(&net.dean, &a, &fresh)), Ok(()));
    assert_eq!(
        check(&net, &chain, &migrate(&a, &a, &fresh)),
        Err(TxError::NotTeacherOrDean { kind: "MigrateStudent" })
    );
    assert_eq!(check(&net, &chain, &migrate(&net.teacher, &a, &b)), Err(TxError::AlreadyRegistered));
    assert_eq!(check(&net, &chain, &migrate(&net.teacher, &a, &a)), Err(TxError::InvalidStudentKey));
    assert!(matches!(check(&net, &chain, &migrate(&net.teacher, &fresh, &a)), Err(TxError::UnknownStudent(_))));
}

// ---------- остатки товаров ----------

#[test]
fn item_runs_out_of_stock() {
    let mut shop = Shop::default_catalog();
    shop.items.push(ShopItem { id: "pen".into(), name: "Ручка".into(), price: 5, stock: Some(1) });
    let net = Net::with_shop(shop);
    let (a, b) = (KeyPair::generate("a"), KeyPair::generate("b"));
    let mut chain = net.with_coins(&a, 20);
    net.commit(&mut chain, vec![net.register(&b), net.grade(&b, "math", SemesterPart::Att1, 20)]);
    net.commit(&mut chain, vec![purchase(&a, "pen", 5, 1)]);
    assert_eq!(check(&net, &chain, &purchase(&b, "pen", 5, 1)), Err(TxError::OutOfStock("Ручка".into())));
    // Товары без остатка не заканчиваются.
    assert_eq!(check(&net, &chain, &purchase(&b, "coffee", 20, 1)), Ok(()));
}

// ---------- бейджи ----------

#[test]
fn badges_are_awarded_by_rules() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let mut chain = net.with_coins(&s, 200); // все оценки по двум предметам на 100 баллов
    for i in 1..=6 {
        net.commit(&mut chain, vec![lesson(&net, &format!("l-{i}"), "math", &[&s])]);
    }
    net.commit(&mut chain, vec![purchase(&s, "tea", 15, 1)]);
    let badges = &chain.state().student(&s.public_key()).unwrap().badges;
    for id in ["first-lesson", "streak", "marathon", "all-parts", "excellent", "first-purchase", "saver"] {
        assert!(badges.contains_key(id), "нет бейджа {id}");
        assert!(badges[id].is_some(), "у бейджа {id} нет блока");
    }
    assert!(!badges.contains_key("on-time"));
}

#[test]
fn badge_stays_after_condition_is_lost() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let mut chain = net.with_coins(&s, 200);
    net.commit(&mut chain, vec![purchase(&s, "mug", 100, 1)]);
    // Баланс упал ниже 200, а «Копилка» осталась.
    assert_eq!(balance(&chain, &s), 100);
    assert!(chain.state().student(&s.public_key()).unwrap().badges.contains_key("saver"));
}

// ---------- совместимость ----------

#[test]
fn new_optional_fields_keep_old_files_hash() {
    let item = ShopItem { id: "tea".into(), name: "Чай".into(), price: 15, stock: None };
    assert!(!serde_json::to_string(&item).unwrap().contains("stock"));
    let mut genesis = Net::new().config.genesis.clone();
    genesis.deans.clear();
    assert!(!serde_json::to_string(&genesis).unwrap().contains("deans"));
}
