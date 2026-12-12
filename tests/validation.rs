//! Тесты правил валидации: на каждое правило из ТЗ — отдельный тест.

mod common;

use common::*;
use unicoin::block::Block;
use unicoin::chain::Blockchain;
use unicoin::config::{Shop, ShopItem};
use unicoin::keys::KeyPair;
use unicoin::storage::Storage;
use unicoin::transaction::{SemesterPart, Transaction, TxPayload};
use unicoin::validation::{BlockError, ChainError, TxError, validate_block, validate_chain, validate_tx};

fn check(net: &Net, chain: &Blockchain, tx: &Transaction) -> Result<(), TxError> {
    validate_tx(tx, chain.state(), &net.config)
}

fn block_error(net: &Net, chain: &Blockchain, block: &Block) -> BlockError {
    validate_block(block, chain.tip(), chain.state(), &net.config, NOW).unwrap_err()
}

fn balance(chain: &Blockchain, student: &KeyPair) -> u64 {
    chain.state().student(&student.public_key()).map_or(0, |s| s.balance)
}

// ---------- общее для всех транзакций ----------

#[test]
fn tx_modified_after_signing_is_rejected() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let chain = net.with_students(&[&s]);
    let mut tx = net.grade(&s, "math", SemesterPart::Att1, 10);
    if let TxPayload::Grade { points, .. } = &mut tx.payload {
        *points = 30;
    }
    assert_eq!(check(&net, &chain, &tx), Err(TxError::InvalidSignature));
}

#[test]
fn tx_with_foreign_signer_is_rejected() {
    // Студент подписывает своим ключом, но выдаёт себя за преподавателя.
    let net = Net::new();
    let s = KeyPair::generate("s");
    let chain = net.with_students(&[&s]);
    let mut tx = Transaction::signed(
        TxPayload::Grade { student: s.public_key(), subject: "math".into(), part: SemesterPart::Att1, points: 30 },
        &s,
    );
    tx.signer = net.teacher.public_key();
    assert_eq!(check(&net, &chain, &tx), Err(TxError::InvalidSignature));
}

// ---------- RegisterStudent ----------

#[test]
fn teacher_registers_student() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let chain = net.chain();
    assert_eq!(check(&net, &chain, &net.register(&s)), Ok(()));
}

#[test]
fn register_signed_by_non_teacher_is_rejected() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let tx = Transaction::signed(TxPayload::RegisterStudent { student: s.public_key() }, &s);
    assert_eq!(check(&net, &net.chain(), &tx), Err(TxError::NotTeacher { kind: "RegisterStudent" }));
    // Валидатор собирает блоки, но начислять и регистрировать не может.
    let tx = Transaction::signed(TxPayload::RegisterStudent { student: s.public_key() }, &net.validators[0]);
    assert_eq!(check(&net, &net.chain(), &tx), Err(TxError::NotTeacher { kind: "RegisterStudent" }));
}

#[test]
fn register_twice_is_rejected() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let chain = net.with_students(&[&s]);
    assert_eq!(check(&net, &chain, &net.register(&s)), Err(TxError::AlreadyRegistered));
}

#[test]
fn register_invalid_key_is_rejected() {
    let net = Net::new();
    let tx = net.teacher_tx(TxPayload::RegisterStudent { student: "not-a-key".into() });
    assert_eq!(check(&net, &net.chain(), &tx), Err(TxError::InvalidStudentKey));
}

// ---------- Attendance ----------

#[test]
fn attendance_credits_two_coins_each() {
    let net = Net::new();
    let (a, b) = (KeyPair::generate("a"), KeyPair::generate("b"));
    let mut chain = net.with_students(&[&a, &b]);
    let tx = net.attendance("l-1", vec![signed_mark(&a, "l-1", "K7M2QX"), manual_mark(&b)]);
    assert_eq!(check(&net, &chain, &tx), Ok(()));
    net.commit(&mut chain, vec![tx]);
    assert_eq!(balance(&chain, &a), 2);
    assert_eq!(balance(&chain, &b), 2);
    let visit = &chain.state().student(&b.public_key()).unwrap().visits[0];
    assert!(visit.manual);
    // 2026-11-28 — 13-я неделя от 2026-09-01: вторая часть семестра.
    assert_eq!(visit.part, SemesterPart::Att2);
}

#[test]
fn attendance_signed_by_student_is_rejected() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let chain = net.with_students(&[&s]);
    let tx = Transaction::signed(attendance_payload("l-1", vec![signed_mark(&s, "l-1", "AAAAAA")]), &s);
    assert_eq!(check(&net, &chain, &tx), Err(TxError::NotTeacher { kind: "Attendance" }));
}

#[test]
fn attendance_lesson_recorded_twice_is_rejected() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let mut chain = net.with_students(&[&s]);
    net.commit(&mut chain, vec![net.attendance("l-1", vec![manual_mark(&s)])]);
    let again = net.attendance("l-1", vec![signed_mark(&s, "l-1", "AAAAAA")]);
    assert_eq!(check(&net, &chain, &again), Err(TxError::DuplicateLesson("l-1".into())));
}

#[test]
fn attendance_with_unregistered_student_is_rejected() {
    let net = Net::new();
    let (a, stranger) = (KeyPair::generate("a"), KeyPair::generate("x"));
    let chain = net.with_students(&[&a]);
    let tx = net.attendance("l-1", vec![manual_mark(&a), manual_mark(&stranger)]);
    assert!(matches!(check(&net, &chain, &tx), Err(TxError::UnknownStudent(_))));
}

#[test]
fn attendance_with_student_twice_is_rejected() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let chain = net.with_students(&[&s]);
    let tx = net.attendance("l-1", vec![signed_mark(&s, "l-1", "AAAAAA"), manual_mark(&s)]);
    assert!(matches!(check(&net, &chain, &tx), Err(TxError::DuplicateStudent(_))));
}

#[test]
fn attendance_with_forged_student_signature_is_rejected() {
    let net = Net::new();
    let (a, b) = (KeyPair::generate("a"), KeyPair::generate("b"));
    let chain = net.with_students(&[&a, &b]);
    // Преподаватель не может выдать «ручную» отметку за отсканированную:
    // подпись студента b сделана над другой парой.
    let mut forged = signed_mark(&b, "l-other", "AAAAAA");
    forged.student = b.public_key();
    let tx = net.attendance("l-1", vec![signed_mark(&a, "l-1", "AAAAAA"), forged]);
    assert!(matches!(check(&net, &chain, &tx), Err(TxError::InvalidStudentSignature(_))));
    // Подпись чужим ключом.
    let mut stolen = signed_mark(&a, "l-1", "AAAAAA");
    stolen.student = b.public_key();
    let tx = net.attendance("l-1", vec![stolen]);
    assert!(matches!(check(&net, &chain, &tx), Err(TxError::InvalidStudentSignature(_))));
}

#[test]
fn attendance_empty_is_rejected() {
    let net = Net::new();
    let tx = net.attendance("l-1", vec![]);
    assert_eq!(check(&net, &net.chain(), &tx), Err(TxError::EmptyAttendance));
}

#[test]
fn attendance_with_bad_fields_is_rejected() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let chain = net.with_students(&[&s]);
    let mut payload = attendance_payload("l-1", vec![manual_mark(&s)]);
    if let TxPayload::Attendance { subject, .. } = &mut payload {
        *subject = "history".into();
    }
    assert_eq!(check(&net, &chain, &net.teacher_tx(payload)), Err(TxError::UnknownSubject("history".into())));

    let mut payload = attendance_payload("l-1", vec![manual_mark(&s)]);
    if let TxPayload::Attendance { date, .. } = &mut payload {
        *date = "2026-02-30".into();
    }
    assert_eq!(check(&net, &chain, &net.teacher_tx(payload)), Err(TxError::InvalidField("date")));

    let tx = net.attendance("L|1", vec![manual_mark(&s)]);
    assert_eq!(check(&net, &chain, &tx), Err(TxError::InvalidField("lesson_id")));
}

// ---------- Grade ----------

#[test]
fn grades_credit_points_as_coins() {
    // Демо-сценарий: Атт 1 = 27, Атт 2 = 24, Финал = 35 → +86 монет.
    let net = Net::new();
    let s = KeyPair::generate("s");
    let mut chain = net.with_students(&[&s]);
    net.commit(
        &mut chain,
        vec![
            net.grade(&s, "math", SemesterPart::Att1, 27),
            net.grade(&s, "math", SemesterPart::Att2, 24),
            net.grade(&s, "math", SemesterPart::Final, 35),
        ],
    );
    assert_eq!(balance(&chain, &s), 86);
}

#[test]
fn grade_signed_by_student_is_rejected() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let chain = net.with_students(&[&s]);
    let tx = Transaction::signed(
        TxPayload::Grade { student: s.public_key(), subject: "math".into(), part: SemesterPart::Final, points: 40 },
        &s,
    );
    assert_eq!(check(&net, &chain, &tx), Err(TxError::NotTeacher { kind: "Grade" }));
}

#[test]
fn grade_out_of_range_is_rejected() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let chain = net.with_students(&[&s]);
    let cases = [(SemesterPart::Att1, 45, 30), (SemesterPart::Att2, 31, 30), (SemesterPart::Final, 41, 40)];
    for (part, points, max) in cases {
        assert_eq!(
            check(&net, &chain, &net.grade(&s, "math", part, points)),
            Err(TxError::PointsOutOfRange { part: part.label(), max, got: points })
        );
        assert_eq!(check(&net, &chain, &net.grade(&s, "math", part, max)), Ok(()));
    }
}

#[test]
fn grade_set_twice_is_rejected() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let mut chain = net.with_students(&[&s]);
    net.commit(&mut chain, vec![net.grade(&s, "math", SemesterPart::Att1, 27)]);
    assert_eq!(
        check(&net, &chain, &net.grade(&s, "math", SemesterPart::Att1, 10)),
        Err(TxError::GradeAlreadySet { part: SemesterPart::Att1.label() })
    );
    // Другая часть семестра и другой предмет — можно.
    assert_eq!(check(&net, &chain, &net.grade(&s, "math", SemesterPart::Att2, 10)), Ok(()));
    assert_eq!(check(&net, &chain, &net.grade(&s, "prog", SemesterPart::Att1, 10)), Ok(()));
}

#[test]
fn grade_for_unknown_student_or_subject_is_rejected() {
    let net = Net::new();
    let (s, stranger) = (KeyPair::generate("s"), KeyPair::generate("x"));
    let chain = net.with_students(&[&s]);
    assert!(matches!(
        check(&net, &chain, &net.grade(&stranger, "math", SemesterPart::Att1, 10)),
        Err(TxError::UnknownStudent(_))
    ));
    assert_eq!(
        check(&net, &chain, &net.grade(&s, "history", SemesterPart::Att1, 10)),
        Err(TxError::UnknownSubject("history".into()))
    );
}

// ---------- Purchase ----------

#[test]
fn purchase_burns_coins_and_creates_order() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let mut chain = net.with_coins(&s, 86);
    let tx = purchase(&s, "coffee", 20, 1);
    assert_eq!(check(&net, &chain, &tx), Ok(()));
    net.commit(&mut chain, vec![tx.clone()]);
    assert_eq!(balance(&chain, &s), 66);
    let order = &chain.state().orders[0];
    assert_eq!((order.id.as_str(), order.item.as_str(), order.price), (tx.id().as_str(), "coffee", 20));
}

#[test]
fn purchase_without_enough_coins_is_rejected() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let chain = net.with_coins(&s, 66);
    assert_eq!(
        check(&net, &chain, &purchase(&s, "hoodie", 300, 1)),
        Err(TxError::InsufficientFunds { balance: 66, price: 300 })
    );
}

#[test]
fn purchase_with_wrong_price_is_rejected() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let chain = net.with_coins(&s, 50);
    assert_eq!(
        check(&net, &chain, &purchase(&s, "coffee", 1, 1)),
        Err(TxError::PriceMismatch { expected: 20, got: 1 })
    );
}

#[test]
fn purchase_of_unknown_item_is_rejected() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let chain = net.with_coins(&s, 50);
    assert_eq!(check(&net, &chain, &purchase(&s, "car", 1, 1)), Err(TxError::UnknownItem("car".into())));
}

#[test]
fn purchase_with_wrong_nonce_is_rejected() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let chain = net.with_coins(&s, 50);
    assert_eq!(
        check(&net, &chain, &purchase(&s, "tea", 15, 2)),
        Err(TxError::InvalidNonce { expected: 1, got: 2 })
    );
}

#[test]
fn same_purchase_sent_twice_is_charged_once() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let mut chain = net.with_coins(&s, 50);
    let tx = purchase(&s, "coffee", 20, 1);

    // Дважды в одной очереди: в блок попадает одна.
    let (accepted, rejected) = chain.split_queue(vec![tx.clone(), tx.clone()]);
    assert_eq!(accepted.len(), 1);
    assert_eq!(rejected[0].1, TxError::InvalidNonce { expected: 2, got: 1 });

    // Дважды в одном блоке: блок отклоняется.
    let both = net.block_in_slot(&chain, chain.tip().slot + 1, vec![tx.clone(), tx.clone()]);
    assert!(matches!(
        block_error(&net, &chain, &both),
        BlockError::InvalidTransaction { position: 1, error: TxError::InvalidNonce { .. } }
    ));

    // Повтор после того, как покупка попала в блок.
    net.commit(&mut chain, vec![tx.clone()]);
    assert_eq!(check(&net, &chain, &tx), Err(TxError::InvalidNonce { expected: 2, got: 1 }));
    assert_eq!(balance(&chain, &s), 30);
}

#[test]
fn purchase_by_non_student_is_rejected() {
    let net = Net::new();
    let stranger = KeyPair::generate("x");
    assert_eq!(check(&net, &net.chain(), &purchase(&stranger, "tea", 15, 1)), Err(TxError::NotStudent));
    // Преподаватель тоже не может тратить: у него нет счёта.
    assert_eq!(check(&net, &net.chain(), &purchase(&net.teacher, "tea", 15, 1)), Err(TxError::NotStudent));
}

#[test]
fn purchase_signed_by_someone_else_is_rejected() {
    let net = Net::new();
    let (s, thief) = (KeyPair::generate("s"), KeyPair::generate("t"));
    let chain = net.with_coins(&s, 50);
    let mut tx = purchase(&thief, "tea", 15, 1);
    tx.signer = s.public_key();
    assert_eq!(check(&net, &chain, &tx), Err(TxError::InvalidSignature));
}

// ---------- блок и правила PoA ----------

#[test]
fn honest_block_is_accepted_and_validators_take_turns() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let mut chain = net.chain();
    net.commit(&mut chain, vec![net.register(&s)]);
    net.commit(&mut chain, vec![net.grade(&s, "math", SemesterPart::Att1, 1)]);
    net.commit(&mut chain, vec![net.grade(&s, "math", SemesterPart::Att2, 1)]);
    let signers: Vec<_> = chain.blocks()[1..].iter().map(|b| net.config.validator(&b.validator).unwrap().name.clone()).collect();
    assert_eq!(signers, ["Кафедра", "Студсовет", "Деканат"]); // слоты 1, 2, 3
}

#[test]
fn block_from_non_validator_is_rejected() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let chain = net.chain();
    let intruder = KeyPair::generate("Чужой");
    let block = net.block_by(&chain, &intruder, 1, vec![net.register(&s)]);
    assert!(matches!(block_error(&net, &chain, &block), BlockError::UnknownValidator(_)));
    // Преподаватель тоже не может собирать блоки.
    let block = net.block_by(&chain, &net.teacher, 1, vec![net.register(&s)]);
    assert!(matches!(block_error(&net, &chain, &block), BlockError::UnknownValidator(_)));
}

#[test]
fn block_in_someone_elses_slot_is_rejected() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let chain = net.chain();
    // Слот 1 — Кафедры, а блок подписал Деканат.
    let block = net.block_by(&chain, &net.validators[0], 1, vec![net.register(&s)]);
    assert_eq!(
        block_error(&net, &chain, &block),
        BlockError::WrongSlot { slot: 1, expected: "Кафедра".into(), got: "Деканат".into() }
    );
}

#[test]
fn block_slot_must_grow() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let mut chain = net.chain();
    let first = net.block_in_slot(&chain, 4, vec![net.register(&s)]);
    chain.add_block(first, NOW).unwrap();
    // Слот 1 принадлежит Кафедре, но он раньше слота 4 предыдущего блока.
    let block = net.block_in_slot(&chain, 1, vec![net.grade(&s, "math", SemesterPart::Att1, 1)]);
    assert_eq!(block_error(&net, &chain, &block), BlockError::SlotNotAfterPrevious { slot: 1, prev: 4 });
    // Два блока в одном слоте тоже нельзя.
    let block = net.block_in_slot(&chain, 4, vec![net.grade(&s, "math", SemesterPart::Att1, 1)]);
    assert_eq!(block_error(&net, &chain, &block), BlockError::SlotNotAfterPrevious { slot: 4, prev: 4 });
}

#[test]
fn block_from_future_slot_is_rejected() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let chain = net.chain();
    let future = (NOW - START) / SLOT + 10;
    let block = net.block_in_slot(&chain, future, vec![net.register(&s)]);
    assert_eq!(block_error(&net, &chain, &block), BlockError::SlotInFuture { slot: future });
}

#[test]
fn block_timestamp_outside_slot_is_rejected() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let chain = net.chain();
    let key = net.owner(1);
    let block = Block::new_signed(1, 1, START + 3 * SLOT, chain.tip().hash.clone(), vec![net.register(&s)], key);
    assert_eq!(block_error(&net, &chain, &block), BlockError::TimestampOutsideSlot { slot: 1 });
}

#[test]
fn block_with_forged_signature_is_rejected() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let chain = net.chain();
    // Деканат подписал блок, но записал в него ключ Кафедры, чей сейчас слот.
    let mut block = net.block_by(&chain, &net.validators[0], 1, vec![net.register(&s)]);
    block.validator = net.validators[1].public_key();
    block.hash = block.calculate_hash();
    assert_eq!(block_error(&net, &chain, &block), BlockError::InvalidSignature);
}

#[test]
fn block_with_tampered_transaction_is_rejected() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let chain = net.with_students(&[&s]);
    let mut block = net.block_in_slot(&chain, 2, vec![net.grade(&s, "math", SemesterPart::Att1, 10)]);
    if let TxPayload::Grade { points, .. } = &mut block.transactions[0].payload {
        *points = 30;
    }
    assert!(matches!(block_error(&net, &chain, &block), BlockError::InvalidHash { .. }));
}

#[test]
fn block_not_linked_to_previous_is_rejected() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let chain = net.chain();
    let key = net.owner(1);
    let block = Block::new_signed(1, 1, START + SLOT, "ab".repeat(32), vec![net.register(&s)], key);
    assert_eq!(block_error(&net, &chain, &block), BlockError::InvalidPrevHash);
    let block = Block::new_signed(2, 1, START + SLOT, chain.tip().hash.clone(), vec![net.register(&s)], key);
    assert_eq!(block_error(&net, &chain, &block), BlockError::InvalidIndex { expected: 1, got: 2 });
}

#[test]
fn empty_block_is_rejected() {
    let net = Net::new();
    let chain = net.chain();
    let block = net.block_in_slot(&chain, 1, vec![]);
    assert_eq!(block_error(&net, &chain, &block), BlockError::Empty);
}

#[test]
fn block_with_invalid_transaction_is_rejected() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let chain = net.with_students(&[&s]);
    let block = net.block_in_slot(&chain, 2, vec![net.grade(&s, "math", SemesterPart::Att1, 45)]);
    assert!(matches!(
        block_error(&net, &chain, &block),
        BlockError::InvalidTransaction { position: 0, error: TxError::PointsOutOfRange { .. } }
    ));
}

#[test]
fn build_block_skips_invalid_transactions_and_empty_queue() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let chain = net.chain();
    let key = net.owner(1);
    assert!(chain.build_block(key, 1, START + SLOT, vec![]).is_none());
    let bad = net.grade(&s, "math", SemesterPart::Att1, 10); // студент ещё не зарегистрирован
    let block = chain.build_block(key, 1, START + SLOT, vec![bad, net.register(&s)]).unwrap();
    assert_eq!(block.transactions.len(), 1);
    assert_eq!(validate_block(&block, chain.tip(), chain.state(), &net.config, NOW).map(|_| ()), Ok(()));
}

// ---------- цепочка ----------

#[test]
fn validate_chain_rebuilds_state() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let mut chain = net.with_coins(&s, 50);
    net.commit(&mut chain, vec![purchase(&s, "coffee", 20, 1)]);
    let state = validate_chain(chain.blocks(), &net.config, NOW).unwrap();
    assert_eq!(state.student(&s.public_key()).unwrap().balance, 30);
    assert_eq!(state.orders.len(), 1);
}

#[test]
fn tampered_grade_in_chain_is_found() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let mut chain = net.with_students(&[&s]);
    net.commit(&mut chain, vec![net.grade(&s, "math", SemesterPart::Att1, 27)]);
    net.commit(&mut chain, vec![purchase(&s, "tea", 15, 1)]);
    let mut blocks = chain.blocks().to_vec();
    if let TxPayload::Grade { points, .. } = &mut blocks[2].transactions[0].payload {
        *points = 30;
    }
    assert!(matches!(
        validate_chain(&blocks, &net.config, NOW),
        Err(ChainError::InvalidBlock { position: 2, error: BlockError::InvalidHash { .. } })
    ));
}

#[test]
fn chain_with_other_genesis_or_shop_is_rejected() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let chain = net.with_students(&[&s]);
    // Те же ключи, но в магазине поменяли цену: genesis-блок уже другой.
    let mut shop = Shop::default_catalog();
    shop.items.push(ShopItem { id: "pen".into(), name: "Ручка".into(), price: 5, stock: None });
    let other = unicoin::config::ChainConfig::new(net.config.genesis.clone(), shop).unwrap();
    assert_eq!(validate_chain(chain.blocks(), &other, NOW).unwrap_err(), ChainError::InvalidGenesis);
}

#[test]
fn longer_chain_wins_and_orphaned_transactions_come_back() {
    let net = Net::new();
    let (a, b) = (KeyPair::generate("a"), KeyPair::generate("b"));
    let base = net.with_students(&[&a, &b]);

    // Наша ветка: один блок с оценкой студенту a.
    let mut ours = base.clone();
    let lost = net.grade(&a, "math", SemesterPart::Att1, 10);
    net.commit(&mut ours, vec![lost.clone()]);
    // Чужая ветка длиннее: два блока, оценки нет.
    let mut theirs = base.clone();
    net.commit(&mut theirs, vec![net.grade(&b, "math", SemesterPart::Att1, 5)]);
    net.commit(&mut theirs, vec![net.grade(&b, "math", SemesterPart::Att2, 5)]);

    assert_eq!(theirs.clone().replace_if_longer(ours.blocks().to_vec(), NOW), Ok(None));
    let orphaned = ours.replace_if_longer(theirs.blocks().to_vec(), NOW).unwrap().unwrap();
    assert_eq!(orphaned, vec![lost]);
    assert_eq!(ours.blocks(), theirs.blocks());
}

#[test]
fn chain_survives_save_and_load() {
    let net = Net::new();
    let s = KeyPair::generate("s");
    let chain = net.with_coins(&s, 40);
    let dir = tempfile::tempdir().unwrap();
    let storage = Storage::new(dir.path());
    storage.save_chain(&chain).unwrap();
    let loaded = storage.load_chain(net.config.clone(), NOW).unwrap();
    assert_eq!(loaded.blocks(), chain.blocks());
    assert_eq!(balance(&loaded, &s), 40);
}
