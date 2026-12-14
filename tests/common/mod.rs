//! Общая обвязка тестов: сеть из трёх валидаторов, преподаватель,
//! студенты с ключами и помощники для сборки блоков в нужный слот.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::sync::Arc;

use unicoin::block::Block;
use unicoin::chain::Blockchain;
use unicoin::config::{
    ChainConfig, Genesis, Member, ParkingTariff, ROLES, RoleHolder, Shop, ShopItem, Subject, Teacher,
};
use unicoin::keys::KeyPair;
use unicoin::transaction::{
    AttendanceEntry, Mark, SemesterPart, Transaction, TxPayload, checkin_message, parking_message,
    purchase_message,
};

pub const START: u64 = 1_800_000_000;
pub const SLOT: u64 = 5;
/// «Сейчас» в тестах: далеко после старта, все нужные слоты уже наступили.
pub const NOW: u64 = START + 100_000;

/// Стартовый фонд университета в тестах.
pub const FUND: u64 = 1_000_000;

/// Каталог с небольшими ценами: с ними удобно считать в тестах.
pub fn catalog() -> Shop {
    let item = |id: &str, name: &str, price, stock| ShopItem { id: id.into(), name: name.into(), price, stock };
    Shop {
        items: vec![
            item("tea", "Чай", 15, None),
            item("coffee", "Кофе", 20, None),
            item("stickers", "Стикерпак", 30, Some(20)),
            item("mug", "Кружка с логотипом", 100, Some(10)),
            item("tshirt", "Футболка", 150, Some(5)),
            item("hoodie", "Худи", 300, Some(3)),
        ],
        parking: Some(ParkingTariff { price_per_hour: 10, hours: vec![1, 2, 4] }),
    }
}

pub struct Net {
    pub validators: Vec<KeyPair>,
    /// Ведёт все предметы (список предметов в genesis пуст).
    pub teacher: KeyPair,
    /// Ведёт только `prog`.
    pub prog_teacher: KeyPair,
    /// Учебная часть деканата.
    pub dean: KeyPair,
    /// Остальные роли: «Нацбанк», ректорат, бухгалтерия и другие.
    pub roles: BTreeMap<&'static str, KeyPair>,
    pub config: Arc<ChainConfig>,
}

pub fn member(k: &KeyPair) -> Member {
    Member {
        name: k.name().to_owned(),
        public_key: k.public_key(),
    }
}

impl Net {
    pub fn new() -> Self {
        Self::with_shop(catalog())
    }

    pub fn with_shop(shop: Shop) -> Self {
        Self::build(shop, FUND)
    }

    /// Сеть, где фонд университета пуст: всё выпускает эмитент.
    pub fn without_money() -> Self {
        Self::build(catalog(), 0)
    }

    fn build(shop: Shop, initial_issue: u64) -> Self {
        let validators = vec![
            KeyPair::generate("Деканат"),
            KeyPair::generate("Кафедра"),
            KeyPair::generate("Студсовет"),
        ];
        let teacher = KeyPair::generate("Преподаватель");
        let prog_teacher = KeyPair::generate("Преподаватель программирования");
        let dean = KeyPair::generate("Учебная часть");
        let roles: BTreeMap<&'static str, KeyPair> =
            ROLES.iter().map(|(id, name)| (*id, KeyPair::generate(name))).collect();
        let genesis = Genesis {
            network_start: START,
            slot_seconds: SLOT,
            validators: validators.iter().map(member).collect(),
            teachers: vec![
                Teacher { name: teacher.name().into(), public_key: teacher.public_key(), subjects: vec![] },
                Teacher {
                    name: prog_teacher.name().into(),
                    public_key: prog_teacher.public_key(),
                    subjects: vec!["prog".into()],
                },
            ],
            deans: vec![member(&dean)],
            subjects: vec![
                Subject { id: "math".into(), name: "Математика".into(), credits: 5 },
                Subject { id: "prog".into(), name: "Программирование".into(), credits: 3 },
            ],
            semester_start: "2026-09-01".into(),
            // Балл = 1 ₸ и запас в фонде: старые правила проверяются теми же числами.
            tenge_per_point: 1,
            roles: roles
                .iter()
                .map(|(role, k)| RoleHolder {
                    role: (*role).into(),
                    name: k.name().into(),
                    public_key: k.public_key(),
                })
                .collect(),
            initial_issue,
        };
        let config = Arc::new(ChainConfig::new(genesis, shop).unwrap());
        Net { validators, teacher, prog_teacher, dean, roles, config }
    }

    pub fn chain(&self) -> Blockchain {
        Blockchain::new(self.config.clone())
    }

    /// Ключ валидатора, которому принадлежит слот.
    pub fn owner(&self, slot: u64) -> &KeyPair {
        &self.validators[(slot % 3) as usize]
    }

    /// Блок поверх вершины, честно собранный владельцем слота `slot`.
    pub fn block_in_slot(&self, chain: &Blockchain, slot: u64, txs: Vec<Transaction>) -> Block {
        self.block_by(chain, self.owner(slot), slot, txs)
    }

    /// Блок поверх вершины, подписанный ключом `key` (не обязательно честно).
    pub fn block_by(&self, chain: &Blockchain, key: &KeyPair, slot: u64, txs: Vec<Transaction>) -> Block {
        let tip = chain.tip();
        Block::new_signed(tip.index + 1, slot, START + slot * SLOT + 1, tip.hash.clone(), txs, key)
    }

    /// Добавляет блок с транзакциями в следующий после вершины слот.
    pub fn commit(&self, chain: &mut Blockchain, txs: Vec<Transaction>) {
        let slot = chain.tip().slot + 1;
        let block = self.block_in_slot(chain, slot, txs);
        chain.add_block(block, NOW).unwrap();
    }

    pub fn teacher_tx(&self, payload: TxPayload) -> Transaction {
        Transaction::signed(payload, &self.teacher)
    }

    pub fn register(&self, student: &KeyPair) -> Transaction {
        self.teacher_tx(TxPayload::RegisterStudent { student: student.public_key() })
    }

    pub fn grade(&self, student: &KeyPair, subject: &str, part: SemesterPart, points: u32) -> Transaction {
        self.teacher_tx(TxPayload::Grade {
            student: student.public_key(),
            subject: subject.into(),
            part,
            points,
        })
    }

    pub fn attendance(&self, lesson_id: &str, entries: Vec<AttendanceEntry>) -> Transaction {
        self.teacher_tx(attendance_payload(lesson_id, entries))
    }

    /// Цепочка с зарегистрированными студентами.
    pub fn with_students(&self, students: &[&KeyPair]) -> Blockchain {
        let mut chain = self.chain();
        self.commit(&mut chain, students.iter().map(|s| self.register(s)).collect());
        chain
    }

    /// Цепочка, где у студента `coins` монет (до 200): оценки по предметам
    /// и частям семестра по порядку, пока не наберётся нужная сумма.
    pub fn with_coins(&self, student: &KeyPair, coins: u32) -> Blockchain {
        let mut chain = self.with_students(&[student]);
        let mut left = coins;
        let mut txs = Vec::new();
        for subject in ["math", "prog"] {
            for part in SemesterPart::ALL {
                let points = left.min(part.max_points());
                if points > 0 {
                    txs.push(self.grade(student, subject, part, points));
                    left -= points;
                }
            }
        }
        assert_eq!(left, 0, "больше 200 монет оценками не набрать");
        self.commit(&mut chain, txs);
        chain
    }
}

pub fn attendance_payload(lesson_id: &str, entries: Vec<AttendanceEntry>) -> TxPayload {
    TxPayload::Attendance {
        lesson_id: lesson_id.into(),
        subject: "math".into(),
        date: "2026-11-28".into(),
        entries,
    }
}

/// Отметка, подписанная самим студентом, как это делает телефон.
pub fn signed_mark(student: &KeyPair, lesson_id: &str, code: &str) -> AttendanceEntry {
    let signature = student.sign(checkin_message(lesson_id, code, &student.public_key()).as_bytes());
    AttendanceEntry {
        student: student.public_key(),
        mark: Mark::Signed { code: code.into(), signature },
    }
}

pub fn manual_mark(student: &KeyPair) -> AttendanceEntry {
    AttendanceEntry { student: student.public_key(), mark: Mark::Manual }
}

/// Оплата парковки, подписанная студентом, как это делает телефон.
pub fn parking(student: &KeyPair, hours: u32, price: u64, nonce: u64) -> Transaction {
    let signer = student.public_key();
    let signature = student.sign(parking_message(hours, price, nonce, &signer).as_bytes());
    Transaction {
        payload: TxPayload::Parking { hours, price, nonce },
        signer,
        signature,
    }
}

/// Посещение пары по предмету `subject`, отметки ручные.
pub fn lesson(net: &Net, lesson_id: &str, subject: &str, students: &[&KeyPair]) -> Transaction {
    net.teacher_tx(TxPayload::Attendance {
        lesson_id: lesson_id.into(),
        subject: subject.into(),
        date: "2026-11-28".into(),
        entries: students.iter().map(|s| manual_mark(s)).collect(),
    })
}

/// Покупка, подписанная студентом, как это делает телефон.
pub fn purchase(student: &KeyPair, item: &str, price: u64, nonce: u64) -> Transaction {
    let signer = student.public_key();
    let signature = student.sign(purchase_message(item, price, nonce, &signer).as_bytes());
    Transaction {
        payload: TxPayload::Purchase { item: item.into(), price, nonce },
        signer,
        signature,
    }
}
