//! Тесты цифрового тенге и смарт-контрактов. Денежный инвариант (сумма
//! счетов = выпущено − погашено) проверяет каждый блок сам.

mod common;

use common::*;
use serde_json::Value;
use unicoin::blind::{ElectionKey, voter};
use unicoin::chain::Blockchain;
use unicoin::contract::{Case, LIBRARY};
use unicoin::keys::KeyPair;
use unicoin::money::{Purse, SHOP, Shortage, TAX, UNIVERSITY};
use unicoin::transaction::{Args, SemesterPart, Transaction, TxPayload, case_id, text_hash};
use unicoin::validation::{BlockError, TxError, validate_tx};

const FAR: u64 = START + 400 * 86_400;

fn args(pairs: &[(&str, &str)]) -> Args {
    pairs.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
}

/// Сеть с развёрнутыми контрактами и студентами.
struct World {
    net: Net,
    chain: Blockchain,
    slot: u64,
}

impl World {
    fn new(students: &[&KeyPair]) -> Self {
        Self::with_net(Net::new(), students)
    }

    fn with_net(net: Net, students: &[&KeyPair]) -> Self {
        let chain = net.chain();
        let mut w = World { net, chain, slot: 0 };
        for (id, code) in LIBRARY {
            w.deploy(id, code, &[]).unwrap_or_else(|e| panic!("{id}: {e}"));
        }
        for s in students {
            let tx = w.net.register(s);
            w.commit(tx).unwrap();
        }
        w
    }

    fn role(&self, role: &str) -> &KeyPair {
        &self.net.roles[role]
    }

    /// Блок с одной транзакцией в следующем слоте.
    fn commit(&mut self, tx: Transaction) -> Result<(), TxError> {
        self.slot += 1;
        validate_tx(&tx, self.chain.state(), &self.net.config)?;
        let block = self.net.block_in_slot(&self.chain, self.slot, vec![tx]);
        match self.chain.add_block(block, FAR) {
            Ok(()) => Ok(()),
            Err(BlockError::InvalidTransaction { error, .. }) => Err(error),
            Err(e) => panic!("{e}"),
        }
    }

    fn nonce(&self, key: &KeyPair) -> u64 {
        self.chain.state().nonce(&key.public_key()) + 1
    }

    fn deploy(&mut self, id: &str, code: &str, params: &[(&str, &str)]) -> Result<(), TxError> {
        let rector = self.role("rector");
        let payload =
            TxPayload::DeployContract { id: id.into(), code: code.into(), params: args(params), nonce: self.nonce(rector) };
        let tx = Transaction::signed(payload, rector);
        self.commit(tx)
    }

    /// Открывает дело, возвращает его номер.
    fn open(&mut self, who: &KeyPair, contract: &str, a: &[(&str, &str)]) -> Result<String, String> {
        let payload = TxPayload::OpenCase { contract: contract.into(), args: args(a), nonce: self.nonce(who) };
        let tx = Transaction::signed(payload, who);
        let id = case_id(&tx.id());
        self.commit(tx).map(|()| id).map_err(|e| e.to_string())
    }

    fn call(&mut self, who: &KeyPair, case: &str, action: &str, a: &[(&str, &str)]) -> Result<(), String> {
        let payload =
            TxPayload::CallCase { case: case.into(), action: action.into(), args: args(a), nonce: self.nonce(who) };
        self.commit(Transaction::signed(payload, who)).map_err(|e| e.to_string())
    }

    /// Действие от имени роли.
    fn act(&mut self, role: &'static str, case: &str, action: &str, a: &[(&str, &str)]) -> Result<(), String> {
        let key = match role {
            "dean" => &self.net.dean,
            "teacher" => &self.net.teacher,
            _ => &self.net.roles[role],
        };
        let payload =
            TxPayload::CallCase { case: case.into(), action: action.into(), args: args(a), nonce: self.nonce(key) };
        self.commit(Transaction::signed(payload, key)).map_err(|e| e.to_string())
    }

    /// Проматывает время до срока дела и запускает его от имени валидатора.
    fn run_deadline(&mut self, case: &str) {
        let deadline = self.case(case).deadline.expect("у дела есть срок");
        self.slot = (deadline - START) / SLOT + 1;
        let key = self.net.owner(self.slot + 1);
        let tx = Transaction::signed(TxPayload::RunDeadline { case: case.into(), deadline }, key);
        // Время в состоянии — время последнего блока, поэтому проверяет сам блок.
        self.slot += 1;
        let block = self.net.block_in_slot(&self.chain, self.slot, vec![tx]);
        self.chain.add_block(block, FAR).unwrap();
    }

    fn case(&self, id: &str) -> &Case {
        &self.chain.state().cases[id]
    }

    fn purse(&self, key: &KeyPair) -> Purse {
        self.chain.state().ledger.purse(&key.public_key())
    }

    fn account(&self, id: &str) -> u64 {
        self.chain.state().balance(id)
    }

    fn grade(&mut self, s: &KeyPair, subject: &str, parts: [u32; 3]) {
        for (part, points) in SemesterPart::ALL.into_iter().zip(parts) {
            let tx = self.net.grade(s, subject, part, points);
            self.commit(tx).unwrap();
        }
    }

    fn actions(&self, id: &str, who: &KeyPair) -> Vec<String> {
        self.chain
            .state()
            .case_actions(&self.net.config, id, &who.public_key())
            .iter()
            .map(|a| a["id"].as_str().unwrap().to_owned())
            .collect()
    }
}

fn student() -> KeyPair {
    KeyPair::generate("студент")
}

// ---------- цифровой тенге ----------

#[test]
fn only_issuer_creates_money_and_debts_are_paid() {
    let net = Net::without_money();
    let s = student();
    let mut w = World::with_net(net, &[&s]);
    let tx = w.net.grade(&s, "math", SemesterPart::Att1, 27);
    w.commit(tx).unwrap();
    // Фонд пуст: оценка стоит, деньги ждут.
    assert_eq!((w.purse(&s).total(), w.chain.state().ledger.debts.len()), (0, 1));

    let issue = |key: &KeyPair, serial| {
        Transaction::signed(TxPayload::Issue { amount: 1000, serial, basis: "п/п №1".into() }, key)
    };
    let by_rector = issue(&w.net.roles["rector"], 1);
    assert!(matches!(w.commit(by_rector), Err(TxError::NotAllowed { .. })));
    let good = issue(&w.net.roles["issuer"], 1);
    w.commit(good.clone()).unwrap();
    assert_eq!(w.purse(&s), Purse::marked(27));
    assert_eq!(w.account(UNIVERSITY), 973);
    // Повтор выпуска не создаёт денег.
    assert_eq!(w.commit(good), Err(TxError::InvalidSerial { expected: 2, got: 1 }));
}

#[test]
fn marked_tenge_cannot_be_transferred_but_can_be_spent() {
    let (a, b) = (student(), student());
    let mut w = World::new(&[&a, &b]);
    w.grade(&a, "math", [30, 0, 0]);
    let tx = Transaction::signed(TxPayload::Transfer { to: b.public_key(), amount: 10, nonce: 1 }, &a);
    assert_eq!(w.commit(tx), Err(TxError::Money(Shortage { available: 0, total: 30, need: 10 })));
    w.commit(purchase(&a, "coffee", 20, 1)).unwrap();
    // Магазин получил обычные тенге и может их погасить.
    assert_eq!(w.chain.state().ledger.purse(SHOP), Purse::free(20));
    let redeem = Transaction::signed(
        TxPayload::Redeem { account: SHOP.into(), amount: 20, nonce: 1 },
        &w.net.roles["merchant"],
    );
    w.commit(redeem).unwrap();
    assert_eq!((w.account(SHOP), w.chain.state().ledger.redeemed), (0, 20));
    // Чужим счётом распоряжаться нельзя.
    let steal = Transaction::signed(TxPayload::Redeem { account: UNIVERSITY.into(), amount: 5, nonce: 2 }, &a);
    assert!(matches!(w.commit(steal), Err(TxError::NotAllowed { .. })));
}

#[test]
fn transfer_replay_and_strangers_are_rejected() {
    let (a, stranger) = (student(), student());
    let worker = KeyPair::generate("сотрудник");
    let mut w = World::new(&[&a]);
    let reg = Transaction::signed(TxPayload::RegisterEmployee { employee: worker.public_key() }, w.role("accountant"));
    w.commit(reg).unwrap();
    let id = w
        .act_open("accountant", "payroll", &[("period", "2026-12"), ("rows", &format!("{};1000", worker.public_key()))])
        .unwrap();
    w.act("rector", &id, "approve", &[]).unwrap();
    let free = w.purse(&worker).free;
    assert!(free > 0);
    let tx = Transaction::signed(TxPayload::Transfer { to: a.public_key(), amount: 100, nonce: 1 }, &worker);
    w.commit(tx.clone()).unwrap();
    assert_eq!(w.purse(&a), Purse::free(100));
    assert_eq!(w.commit(tx), Err(TxError::InvalidNonce { expected: 2, got: 1 }));
    let out = Transaction::signed(TxPayload::Transfer { to: stranger.public_key(), amount: 1, nonce: 2 }, &worker);
    assert_eq!(w.commit(out), Err(TxError::UnknownRecipient));
}

impl World {
    fn act_open(&mut self, role: &'static str, contract: &str, a: &[(&str, &str)]) -> Result<String, String> {
        let key = &self.net.roles[role];
        let payload = TxPayload::OpenCase { contract: contract.into(), args: args(a), nonce: self.nonce(key) };
        let tx = Transaction::signed(payload, key);
        let id = case_id(&tx.id());
        self.commit(tx).map(|()| id).map_err(|e| e.to_string())
    }
}

// ---------- движок ----------

const TOY: &str = r#"
fn info() { #{ title: "Проба" } }
fn open(args) { this.n = 1; }
fn do_inc(args) { this.n += 1; }
fn do_loop(args) { this.n = 99; loop { } }
fn do_boom(args) { this.n = 99; hold(5); throw "передумал"; }
fn do_rob(args) { hold_university(1000); }
fn do_bad(args) { this.n = nothing_like_this(1); }
fn helper(args) { this.n = 777; }
fn actions() { [] }
"#;

#[test]
fn failed_call_changes_nothing() {
    let s = student();
    let mut w = World::new(&[&s]);
    w.grade(&s, "math", [30, 0, 0]);
    w.deploy("toy", TOY, &[]).unwrap();
    let id = w.open(&s, "toy", &[]).unwrap();
    w.call(&s, &id, "inc", &[]).unwrap();
    assert_eq!(w.call(&s, &id, "boom", &[]).unwrap_err(), "передумал");
    assert_eq!(w.call(&s, &id, "loop", &[]).unwrap_err(), "контракт превысил лимит операций");
    assert!(w.call(&s, &id, "rob", &[]).unwrap_err().contains("ректорат"));
    assert!(w.call(&s, &id, "bad", &[]).unwrap_err().starts_with("ошибка в коде контракта"));
    // Внутреннюю функцию снаружи не вызвать.
    assert!(w.call(&s, &id, "helper", &[]).is_err());
    assert_eq!(w.case(&id).data["n"], Value::from(2));
    assert_eq!(w.purse(&s).total(), 30);
}

#[test]
fn only_rector_deploys_and_broken_code_is_rejected() {
    let s = student();
    let mut w = World::new(&[&s]);
    let tx = Transaction::signed(
        TxPayload::DeployContract { id: "evil".into(), code: TOY.into(), params: Args::new(), nonce: 1 },
        &s,
    );
    assert!(matches!(w.commit(tx), Err(TxError::NotAllowed { .. })));
    assert!(matches!(w.deploy("x", "fn open(", &[]), Err(TxError::Contract(_))));
    assert!(matches!(w.deploy("x", "fn open(a) {}", &[]), Err(TxError::Contract(_))));
}

#[test]
fn open_cases_keep_their_contract_version() {
    let s = student();
    let mut w = World::new(&[&s]);
    w.deploy("toy", TOY, &[]).unwrap();
    let old = w.open(&s, "toy", &[]).unwrap();
    w.deploy("toy", &TOY.replace("this.n += 1", "this.n += 100"), &[]).unwrap();
    let new = w.open(&s, "toy", &[]).unwrap();
    w.call(&s, &old, "inc", &[]).unwrap();
    w.call(&s, &new, "inc", &[]).unwrap();
    assert_eq!((w.case(&old).data["n"].as_i64(), w.case(&new).data["n"].as_i64()), (Some(2), Some(101)));
}

#[test]
fn deadline_is_run_only_by_validator_and_only_when_due() {
    let s = student();
    let mut w = World::new(&[&s]);
    let id = w.open(&s, "spravka", &[("kind", "kazenergy"), ("lang", "ru"), ("form", "e")]).unwrap();
    let deadline = w.case(&id).deadline.unwrap();
    let early = Transaction::signed(TxPayload::RunDeadline { case: id.clone(), deadline }, &w.net.validators[0]);
    assert_eq!(w.commit(early), Err(TxError::NotDue));
    let by_student = Transaction::signed(TxPayload::RunDeadline { case: id.clone(), deadline }, &s);
    assert!(matches!(w.commit(by_student), Err(TxError::NotAllowed { .. })));
    w.run_deadline(&id);
    assert_eq!(w.case(&id).status, "Отдел просрочил ответ");
    // Просрочка не закрывает заявку: отдел ещё может ответить.
    w.act("dean", &id, "approve", &[]).unwrap();
    assert_eq!(w.case(&id).status, "Справка выдана");
}

// ---------- запросы студента ----------

#[test]
fn simple_certificate_is_issued_instantly() {
    let (s, stranger) = (student(), student());
    let mut w = World::new(&[&s]);
    let form = [("kind", "place"), ("lang", "kk"), ("form", "e")];
    let id = w.open(&s, "spravka", &form).unwrap();
    assert!(w.case(&id).closed);
    let doc = &w.chain.state().documents["UC-000001"];
    assert_eq!((doc.student.as_str(), doc.case.as_str()), (s.public_key().as_str(), id.as_str()));
    assert!(doc.valid_until.is_some());
    assert!(w.open(&stranger, "spravka", &form).unwrap_err().contains("зарегистрированный"));
    assert!(w.open(&s, "spravka", &[("kind", "diplom"), ("lang", "ru"), ("form", "e")]).is_err());
}

#[test]
fn certificate_for_military_office_needs_that_office() {
    let s = student();
    let mut w = World::new(&[&s]);
    let id = w
        .open(&s, "spravka", &[("kind", "voenkomat"), ("lang", "ru"), ("form", "paper"), ("region", "Алматы")])
        .unwrap();
    assert_eq!(w.actions(&id, w.role("military")), ["approve", "reject"]);
    assert!(w.actions(&id, &w.net.dean).is_empty());
    assert!(w.act("dean", &id, "approve", &[]).is_err());
    assert!(w.act("military", &id, "reject", &[]).unwrap_err().contains("причину"));
    w.act("military", &id, "approve", &[]).unwrap();
    assert_eq!(w.chain.state().documents["UC-000001"].fields["Область, город"], "Алматы");
    assert!(w.act("military", &id, "approve", &[]).unwrap_err().contains("закрыто"));
}

#[test]
fn transcript_is_paid_and_issued() {
    let s = student();
    let mut w = World::new(&[&s]);
    let form = [("kind", "all"), ("lang", "en")];
    assert!(w.open(&s, "transcript", &form).unwrap_err().contains("недостаточно"));
    w.grade(&s, "math", [30, 30, 40]);
    w.grade(&s, "prog", [30, 30, 40]);
    let before = w.account(UNIVERSITY);
    w.open(&s, "transcript", &form).unwrap();
    assert_eq!((w.purse(&s).total(), w.account(UNIVERSITY)), (0, before + 200));
    assert_eq!(w.chain.state().documents.len(), 1);
}

fn dorm_world(students: &[&KeyPair], params: &[(&str, &str)]) -> World {
    let mut w = World::new(students);
    let code = LIBRARY.iter().find(|(id, _)| *id == "dormitory").unwrap().1;
    w.deploy("dormitory", code, params).unwrap();
    for s in students {
        w.grade(s, "math", [30, 30, 40]);
    }
    w
}

#[test]
fn dormitory_holds_deposit_and_returns_it_minus_damage() {
    let s = student();
    let mut w = dorm_world(&[&s], &[("deposit", "60")]);
    let id = w.open(&s, "dormitory", &[("room", "2")]).unwrap();
    assert_eq!((w.purse(&s).marked, w.case(&id).held), (40, Purse::marked(60)));
    assert!(w.act("dorm", &id, "settle", &[("number", "1")]).is_err(), "сначала офис регистратора");
    w.act("dean", &id, "approve", &[]).unwrap();
    w.act("dorm", &id, "settle", &[("number", "412")]).unwrap();
    assert_eq!(w.case(&id).status, "Заселён, комната 412");
    assert!(w.open(&s, "dormitory", &[("room", "2")]).unwrap_err().contains("уже есть"));
    assert!(w.act("dorm", &id, "checkout", &[("damage", "61")]).is_err());
    w.act("dorm", &id, "checkout", &[("damage", "10")]).unwrap();
    // Возврат — теми же маркированными тенге, что и были.
    assert_eq!(w.purse(&s), Purse::marked(90));
    assert!(w.case(&id).closed);
}

#[test]
fn dormitory_refunds_when_nobody_answers_and_frees_the_place() {
    let (a, b) = (student(), student());
    let mut w = dorm_world(&[&a, &b], &[("deposit", "60"), ("places", "1")]);
    let id = w.open(&a, "dormitory", &[("room", "any")]).unwrap();
    assert!(w.open(&b, "dormitory", &[("room", "any")]).unwrap_err().contains("мест нет"));
    w.run_deadline(&id);
    assert_eq!(w.purse(&a).total(), 100);
    assert!(w.case(&id).closed && w.case(&id).status.contains("залог возвращён"));
    w.open(&b, "dormitory", &[("room", "any")]).unwrap();
}

#[test]
fn fx_payment_is_released_only_after_exam() {
    let s = student();
    let mut w = World::new(&[&s]);
    w.grade(&s, "prog", [30, 30, 40]); // деньги на оплату
    assert!(w.open(&s, "fx", &[("subject", "math")]).unwrap_err().contains("не все оценки"));
    assert!(w.open(&s, "fx", &[("subject", "prog")]).unwrap_err().contains("не нужна"));
    w.grade(&s, "math", [15, 15, 5]);
    let code = LIBRARY.iter().find(|(id, _)| *id == "fx").unwrap().1;
    w.deploy("fx", code, &[("price_per_credit", "10")]).unwrap();
    let id = w.open(&s, "fx", &[("subject", "math")]).unwrap();
    assert_eq!(w.case(&id).held.total(), 50); // 5 кредитов × 10
    assert!(w.act("teacher", &id, "result", &[("points", "30")]).is_err(), "без допуска нельзя");
    w.act("dean", &id, "approve", &[]).unwrap();
    let (fund, money) = (w.account(UNIVERSITY), w.purse(&s).total());
    assert!(w.act("teacher", &id, "result", &[("points", "41")]).is_err());
    w.act("teacher", &id, "result", &[("points", "30")]).unwrap();
    // Оценка выросла, но за пересдачу тенге не доплачивают.
    assert_eq!((w.account(UNIVERSITY), w.purse(&s).total()), (fund + 50, money));
    assert!(w.case(&id).status.contains("было 35, стало 60"));
}

#[test]
fn fx_money_comes_back_without_exam() {
    let s = student();
    let mut w = World::new(&[&s]);
    w.grade(&s, "math", [15, 15, 5]);
    let code = LIBRARY.iter().find(|(id, _)| *id == "fx").unwrap().1;
    w.deploy("fx", code, &[("price_per_credit", "5")]).unwrap();
    let id = w.open(&s, "fx", &[("subject", "math")]).unwrap();
    assert!(w.open(&s, "fx", &[("subject", "math")]).is_err(), "дважды оплатить нельзя");
    w.act("dean", &id, "approve", &[]).unwrap();
    w.run_deadline(&id);
    assert_eq!(w.purse(&s).total(), 35);
    w.open(&s, "fx", &[("subject", "math")]).unwrap();
}

#[test]
fn appeal_needs_teacher_and_registrar() {
    let s = student();
    let mut w = World::new(&[&s]);
    w.grade(&s, "math", [20, 20, 20]);
    let id = w.open(&s, "appeal", &[("subject", "math"), ("part", "Att1")]).unwrap();
    assert!(w.act("dean", &id, "approve", &[]).is_err());
    w.act("teacher", &id, "answer", &[("points", "25")]).unwrap();
    assert!(w.act("teacher", &id, "approve", &[]).is_err(), "одной подписи мало");
    w.act("dean", &id, "approve", &[]).unwrap();
    assert_eq!(w.purse(&s).total(), 65);
    let grades = &w.chain.state().student(&s.public_key()).unwrap().grades;
    assert_eq!(grades[&("math".to_owned(), SemesterPart::Att1)], 25);
}

#[test]
fn clearance_list_collects_signatures_in_parallel() {
    let s = student();
    let mut w = World::new(&[&s]);
    let id = w.open(&s, "obhodnoy", &[("kind", "full")]).unwrap();
    assert!(w.act("dean", &id, "sign", &[]).is_err(), "офис регистратора — последний");
    w.act("library", &id, "debt", &[("note", "сдать «Calculus»")]).unwrap();
    for role in ["dorm", "military", "accountant"] {
        w.act(role, &id, "sign", &[]).unwrap();
    }
    assert!(w.act("dean", &id, "sign", &[]).is_err(), "за библиотекой ещё долг");
    w.act("library", &id, "sign", &[]).unwrap();
    w.act("dean", &id, "sign", &[]).unwrap();
    assert!(w.case(&id).closed);
    assert_eq!(w.chain.state().documents["UC-000001"].title, "Обходной лист");
}

#[test]
fn route_request_goes_in_order() {
    let s = student();
    let mut w = World::new(&[&s]);
    let id = w.open(&s, "zayavka", &[("kind", "mobility"), ("topic", "TU Wien, Австрия")]).unwrap();
    assert!(w.act("rector", &id, "approve", &[]).is_err());
    w.act("dean", &id, "approve", &[]).unwrap();
    w.act("rector", &id, "approve", &[]).unwrap();
    assert_eq!(w.case(&id).status, "Согласовано всеми");
}

#[test]
fn graduate_survey_is_accepted_once() {
    let s = student();
    let mut w = World::new(&[&s]);
    let hash = text_hash("ответы");
    w.open(&s, "anketa", &[("private_hash", &hash)]).unwrap();
    assert!(w.open(&s, "anketa", &[("private_hash", &hash)]).unwrap_err().contains("уже сдана"));
}

// ---------- стипендия и зарплата ----------

fn fund(w: &mut World, amount: u64) {
    let rector = w.role("rector");
    let payload = TxPayload::FundContract { contract: "scholarship".into(), amount, nonce: w.nonce(rector) };
    let tx = Transaction::signed(payload, rector);
    w.commit(tx).unwrap();
}

#[test]
fn scholarship_follows_the_70_and_90_rule() {
    let (a, b, c) = (student(), student(), student());
    let mut w = World::new(&[&a, &b, &c]);
    fund(&mut w, 400_000);
    for (s, math, prog) in [(&a, [27, 27, 36], [30, 30, 30]), (&b, [30, 30, 40], [20, 20, 30]), (&c, [30, 30, 40], [20, 20, 29])] {
        w.grade(s, "math", math);
        w.grade(s, "prog", prog);
    }
    w.open(&a, "scholarship", &[]).unwrap(); // 90 и 90
    w.open(&b, "scholarship", &[]).unwrap(); // 100 и 70
    // Стипендия — свободные тенге: ими можно распоряжаться как угодно.
    assert_eq!((w.purse(&a).free, w.purse(&b).free), (60_228, 52_372));
    assert!(w.open(&c, "scholarship", &[]).unwrap_err().contains("69")); // 100 и 69
    assert!(w.open(&a, "scholarship", &[]).unwrap_err().contains("уже назначена"));
}

#[test]
fn scholarship_pays_every_month_by_itself_and_waits_for_money() {
    let s = student();
    let mut w = World::new(&[&s]);
    w.grade(&s, "math", [30, 30, 40]);
    w.grade(&s, "prog", [30, 30, 40]);
    let id = w.open(&s, "scholarship", &[]).unwrap();
    assert!(w.case(&id).status.contains("не хватает денег"));
    fund(&mut w, 5 * 60_228);
    for i in 1..=5 {
        w.run_deadline(&id);
        assert_eq!(w.purse(&s).free, i * 60_228);
    }
    assert!(w.case(&id).closed);
}

#[test]
fn payroll_needs_two_signatures_and_withholds_taxes() {
    let (a, b) = (KeyPair::generate("a"), KeyPair::generate("b"));
    let mut w = World::new(&[]);
    for e in [&a, &b] {
        let tx = Transaction::signed(TxPayload::RegisterEmployee { employee: e.public_key() }, w.role("accountant"));
        w.commit(tx).unwrap();
    }
    let rows = format!("{};400000\n{};100000", a.public_key(), b.public_key());
    let id = w.act_open("accountant", "payroll", &[("period", "2026-12"), ("rows", &rows)]).unwrap();
    assert!(w.act("accountant", &id, "approve", &[]).is_err(), "бухгалтерия сама себе не подпишет");
    let before = w.account(UNIVERSITY);
    w.act("rector", &id, "approve", &[]).unwrap();
    // 400 000: ОПВ 40 000, ВОСМС 8 000, ИПН (400 000 − 48 000 − 129 750) × 10% = 22 225.
    assert_eq!(w.purse(&a), Purse::free(400_000 - 40_000 - 8_000 - 22_225));
    // 100 000: после вычета налог не берётся.
    assert_eq!(w.purse(&b), Purse::free(88_000));
    assert_eq!(w.account(UNIVERSITY), before - 500_000);
    assert_eq!(w.account(TAX), 70_225 + 12_000);

    let twice = format!("{};1\n{};1", a.public_key(), a.public_key());
    assert!(w.act_open("accountant", "payroll", &[("period", "2026-12"), ("rows", &twice)]).is_err());
}

#[test]
fn payroll_without_money_fails_as_a_whole() {
    let a = KeyPair::generate("a");
    let mut w = World::new(&[]);
    let tx = Transaction::signed(TxPayload::RegisterEmployee { employee: a.public_key() }, w.role("accountant"));
    w.commit(tx).unwrap();
    let rows = format!("{};{}", a.public_key(), FUND + 1);
    let id = w.act_open("accountant", "payroll", &[("period", "2026-12"), ("rows", &rows)]).unwrap();
    assert!(w.act("rector", &id, "approve", &[]).unwrap_err().contains("недостаточно"));
    assert_eq!((w.account(UNIVERSITY), w.purse(&a).total()), (FUND, 0));
}

// ---------- меморандум ----------

#[test]
fn memorandum_needs_invited_partner_and_same_file() {
    let (partner, other) = (KeyPair::generate("партнёр"), KeyPair::generate("чужой"));
    let mut w = World::new(&[]);
    let (file, invite) = (text_hash("pdf"), "секрет-из-ссылки");
    let until = (START + 30 * 86_400).to_string();
    let id = w
        .act_open("rector", "memorandum", &[
            ("kind", "memo"), ("title", "О практике"), ("file_hash", &file), ("partner", "ТОО «Пример»"),
            ("valid_to", &until), ("invite_hash", &text_hash(invite)),
        ])
        .unwrap();
    let sign = |inv: &'static str, f: String| [("invite", inv.to_owned()), ("file_hash", f), ("person", "Директор".to_owned())];
    let try_sign = |w: &mut World, who: &KeyPair, a: [(&str, String); 3]| {
        let a: Vec<(&str, &str)> = a.iter().map(|(k, v)| (*k, v.as_str())).collect();
        w.call(who, &id, "sign", &a)
    };
    assert!(try_sign(&mut w, &other, sign("наугад", file.clone())).unwrap_err().contains("приглашение"));
    assert!(try_sign(&mut w, &partner, sign(invite, text_hash("другой pdf"))).unwrap_err().contains("файл"));
    try_sign(&mut w, &partner, sign(invite, file.clone())).unwrap();
    assert_eq!(w.case(&id).data["active"], Value::Bool(true));
    w.run_deadline(&id);
    assert_eq!(w.case(&id).status, "Срок действия закончился");
}

#[test]
fn order_is_active_at_once() {
    let mut w = World::new(&[]);
    let until = (START + 86_400).to_string();
    let id = w
        .act_open("rector", "memorandum", &[("kind", "order"), ("title", "Приказ №1"), ("file_hash", &text_hash("x")), ("valid_to", &until)])
        .unwrap();
    assert_eq!(w.case(&id).status, "Приказ действует");
}

// ---------- выборы ----------

#[test]
fn secret_election_counts_one_vote_per_student() {
    let voters = [student(), student(), student()];
    let mut w = World::new(&voters.iter().collect::<Vec<_>>());
    let key = ElectionKey::generate().unwrap();
    let id = w
        .act_open("election", "election", &[("title", "Президент"), ("candidates", "Айгерим\n Тимур \n"), ("minutes", "60"), ("n", &key.n)])
        .unwrap();

    let mut ballots = Vec::new();
    for v in &voters {
        let ballot = KeyPair::generate("одноразовый");
        let (blinded, r) = voter::blind(&key.n, &id, &ballot.public_key());
        w.call(v, &id, "request", &[("blinded", &blinded)]).unwrap();
        // Второй бюллетень тому же студенту не дадут.
        assert!(w.call(v, &id, "request", &[("blinded", &blinded)]).is_err());
        let sig = key.sign_blinded(&blinded).unwrap();
        assert!(w.act("election", &id, "grant", &[("voter", &v.public_key()), ("signature", "ff")]).is_err());
        w.act("election", &id, "grant", &[("voter", &v.public_key()), ("signature", &sig)]).unwrap();
        ballots.push((ballot, voter::unblind(&key.n, &sig, &r)));
    }
    for (i, (ballot, credential)) in ballots.iter().enumerate() {
        let choice = if i == 0 { "0" } else { "1" };
        w.call(ballot, &id, "vote", &[("candidate", choice), ("credential", credential)]).unwrap();
        assert!(w.call(ballot, &id, "vote", &[("candidate", choice), ("credential", credential)]).is_err());
    }
    // Чужой ключ с чужим бюллетенем не голосует.
    let thief = KeyPair::generate("вор");
    assert!(w.call(&thief, &id, "vote", &[("candidate", "0"), ("credential", &ballots[0].1)]).is_err());

    // Ключ комиссии украли и напечатали лишний бюллетень: подпись верная,
    // но голосов не может быть больше, чем выдано бюллетеней.
    let (blinded, r) = voter::blind(&key.n, &id, &thief.public_key());
    let forged = voter::unblind(&key.n, &key.sign_blinded(&blinded).unwrap(), &r);
    let extra = w.call(&thief, &id, "vote", &[("candidate", "0"), ("credential", &forged)]);
    assert!(extra.unwrap_err().contains("больше, чем выдано"));

    // Тайна: в голосах нет ни одного ключа студента.
    let used = w.case(&id).data["used"].to_string();
    assert!(voters.iter().all(|v| !used.contains(&v.public_key())));

    w.run_deadline(&id);
    let case = w.case(&id);
    assert_eq!((case.data["winner"].as_str(), case.data["total"].as_i64()), (Some("Тимур"), Some(3)));
    let late = KeyPair::generate("опоздавший");
    assert!(w.call(&late, &id, "vote", &[]).unwrap_err().contains("закрыто"));
}

#[test]
fn new_phone_gives_no_second_vote_or_scholarship() {
    let (old, new) = (student(), student());
    let mut w = World::new(&[&old]);
    w.grade(&old, "math", [30, 30, 40]);
    w.grade(&old, "prog", [30, 30, 40]);
    fund(&mut w, 400_000);
    w.open(&old, "scholarship", &[]).unwrap();
    let key = ElectionKey::generate().unwrap();
    let id = w
        .act_open("election", "election", &[("title", "П"), ("candidates", "А\nБ"), ("minutes", "60"), ("n", &key.n)])
        .unwrap();
    let (blinded, _) = voter::blind(&key.n, &id, "k");
    w.call(&old, &id, "request", &[("blinded", &blinded)]).unwrap();

    let tx = Transaction::signed(TxPayload::MigrateStudent { old: old.public_key(), new: new.public_key() }, &w.net.dean);
    w.commit(tx).unwrap();
    assert_eq!(w.purse(&new).free, 60_228);
    assert!(w.open(&new, "scholarship", &[]).unwrap_err().contains("уже назначена"));
    assert!(w.call(&new, &id, "request", &[("blinded", &blinded)]).unwrap_err().contains("уже получили"));
}

#[test]
fn every_library_contract_describes_its_form() {
    let w = World::new(&[]);
    for (id, _) in LIBRARY {
        let info = w.chain.state().contract_info(id).unwrap();
        assert!(info["title"].is_string() && info["fields"].is_array() && info["who"].is_string(), "{id}");
    }
}
