//! Конфигурация: `genesis.json` и `shop.json` (одинаковые у всех узлов)
//! и `node.toml` (свой у каждого узла).
//!
//! `genesis.json` и `shop.json` — часть правил консенсуса: по ним проверяются
//! роли, предметы и цены. Их хеш записан в genesis-блок, поэтому узел
//! с другим каталогом или другим списком валидаторов просто не примет
//! чужую цепочку, а не начнёт тихо расходиться с остальными.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::keys::is_valid_public_key;
use crate::time::parse_date;
use crate::transaction::SemesterPart;

/// Валидатор: имя и публичный ключ.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    pub name: String,
    pub public_key: String,
}

/// Преподаватель и предметы, по которым он может ставить оценки
/// и записывать посещаемость.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Teacher {
    pub name: String,
    pub public_key: String,
    /// Пустой список — все предметы. Так читаются `genesis.json`,
    /// созданные до появления этого поля: их хеш при этом не меняется.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subjects: Vec<String>,
}

/// Кредиты предмета, если в `genesis.json` они не указаны.
pub const DEFAULT_CREDITS: u32 = 5;

fn default_credits() -> u32 {
    DEFAULT_CREDITS
}

fn is_default_credits(credits: &u32) -> bool {
    *credits == DEFAULT_CREDITS
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subject {
    pub id: String,
    pub name: String,
    /// Кредиты для расчёта GPA. Значение по умолчанию в файл не пишется,
    /// чтобы старые `genesis.json` давали тот же хеш.
    #[serde(default = "default_credits", skip_serializing_if = "is_default_credits")]
    pub credits: u32,
}

/// Содержимое `genesis.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Genesis {
    /// Время старта сети (секунды Unix): начало слота 0.
    pub network_start: u64,
    pub slot_seconds: u64,
    /// Порядок важен: слот `n` принадлежит `validators[n % len]`.
    pub validators: Vec<Member>,
    pub teachers: Vec<Teacher>,
    /// Учебная часть деканата: вторая подпись под исправлением оценки.
    /// В старых `genesis.json` поля нет — исправления там недоступны.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deans: Vec<Member>,
    pub subjects: Vec<Subject>,
    /// Первый день семестра, `YYYY-MM-DD`. По нему посещения делятся
    /// на части семестра: недели 1–7, 8–14 и всё, что дальше.
    pub semester_start: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShopItem {
    pub id: String,
    pub name: String,
    pub price: u64,
    /// Сколько штук на семестр. Нет поля — без ограничений.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stock: Option<u32>,
}

/// Тариф парковки: цена часа и разрешённые длительности.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParkingTariff {
    pub price_per_hour: u64,
    pub hours: Vec<u32>,
}

impl Default for ParkingTariff {
    fn default() -> Self {
        ParkingTariff {
            price_per_hour: 10,
            hours: vec![1, 2, 4],
        }
    }
}

/// Содержимое `shop.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shop {
    pub items: Vec<ShopItem>,
    /// Тариф парковки. Нет поля (старые `shop.json`) — тариф по умолчанию.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parking: Option<ParkingTariff>,
}

impl Shop {
    /// Каталог из ТЗ и тариф парковки. `genesis` записывает его в `shop.json`,
    /// если файла ещё нет.
    pub fn default_catalog() -> Self {
        let item = |id: &str, name: &str, price, stock| ShopItem {
            id: id.into(),
            name: name.into(),
            price,
            stock,
        };
        Shop {
            items: vec![
                item("tea", "Чай", 15, None),
                item("coffee", "Кофе", 20, None),
                item("stickers", "Стикерпак", 30, Some(20)),
                item("mug", "Кружка с логотипом", 100, Some(10)),
                item("tshirt", "Футболка", 150, Some(5)),
                item("hoodie", "Худи", 300, Some(3)),
            ],
            parking: Some(ParkingTariff::default()),
        }
    }
}

/// Правила сети: genesis + каталог, проверенные при загрузке.
#[derive(Debug, Clone)]
pub struct ChainConfig {
    pub genesis: Genesis,
    pub shop: Shop,
    parking: ParkingTariff,
    semester_start_day: i64,
    hash: String,
}

impl ChainConfig {
    pub fn new(genesis: Genesis, shop: Shop) -> anyhow::Result<Self> {
        ensure!(genesis.slot_seconds > 0, "slot_seconds должен быть больше нуля");
        ensure!(!genesis.validators.is_empty(), "нужен хотя бы один валидатор");
        let mut keys = HashSet::new();
        let members = genesis
            .validators
            .iter()
            .chain(&genesis.deans)
            .map(|m| (&m.name, &m.public_key))
            .chain(genesis.teachers.iter().map(|t| (&t.name, &t.public_key)));
        for (name, key) in members {
            ensure!(is_valid_public_key(key), "у «{name}» неверный публичный ключ");
            ensure!(keys.insert(key), "ключ «{name}» встречается дважды");
        }
        let mut ids = HashSet::new();
        for s in &genesis.subjects {
            ensure!(is_valid_id(&s.id), "id предмета «{}»: только a-z, 0-9, - и _", s.id);
            ensure!(ids.insert(&s.id), "предмет {} встречается дважды", s.id);
            ensure!((1..=30).contains(&s.credits), "у предмета {} кредитов должно быть от 1 до 30", s.id);
        }
        for t in &genesis.teachers {
            for s in &t.subjects {
                ensure!(ids.contains(s), "у преподавателя «{}» указан неизвестный предмет {s}", t.name);
            }
        }
        let parking = shop.parking.clone().unwrap_or_default();
        ensure!(parking.price_per_hour > 0, "цена часа парковки должна быть больше нуля");
        ensure!(!parking.hours.is_empty(), "у парковки нужен хотя бы один вариант длительности");
        ensure!(
            parking.hours.iter().all(|h| (1..=24).contains(h)),
            "длительность парковки — от 1 до 24 часов"
        );
        let semester_start_day = parse_date(&genesis.semester_start)
            .with_context(|| format!("semester_start «{}» — не дата YYYY-MM-DD", genesis.semester_start))?;
        let mut ids = HashSet::new();
        for item in &shop.items {
            ensure!(is_valid_id(&item.id), "id товара «{}»: только a-z, 0-9, - и _", item.id);
            ensure!(ids.insert(&item.id), "товар {} встречается дважды", item.id);
            ensure!(item.price > 0, "у товара {} цена должна быть больше нуля", item.id);
        }

        let mut hasher = Sha256::new();
        hasher.update(b"unicoin-genesis|");
        hasher.update(serde_json::to_vec(&genesis)?);
        hasher.update(b"|");
        hasher.update(serde_json::to_vec(&shop)?);
        let hash = hex::encode(hasher.finalize());
        Ok(ChainConfig {
            genesis,
            shop,
            parking,
            semester_start_day,
            hash,
        })
    }

    pub fn load(genesis_path: &Path, shop_path: &Path) -> anyhow::Result<Self> {
        let genesis = read_json(genesis_path)?;
        let shop = read_json(shop_path)?;
        Self::new(genesis, shop).with_context(|| {
            format!("{} или {} заполнены неверно", genesis_path.display(), shop_path.display())
        })
    }

    /// SHA-256 от genesis и каталога. Записывается в `prev_hash` genesis-блока.
    pub fn hash(&self) -> &str {
        &self.hash
    }

    // ---------- слоты ----------

    /// Номер слота в момент `unix`. До старта сети слотов нет.
    pub fn slot_at(&self, unix: u64) -> Option<u64> {
        unix.checked_sub(self.genesis.network_start)
            .map(|d| d / self.genesis.slot_seconds)
    }

    pub fn slot_start(&self, slot: u64) -> u64 {
        self.genesis.network_start + slot * self.genesis.slot_seconds
    }

    /// Чей ход в слоте `slot`.
    pub fn validator_for(&self, slot: u64) -> &Member {
        let v = &self.genesis.validators;
        &v[(slot % v.len() as u64) as usize]
    }

    pub fn validator(&self, key: &str) -> Option<&Member> {
        self.genesis.validators.iter().find(|m| m.public_key == key)
    }

    pub fn teacher(&self, key: &str) -> Option<&Teacher> {
        self.genesis.teachers.iter().find(|m| m.public_key == key)
    }

    pub fn is_teacher(&self, key: &str) -> bool {
        self.teacher(key).is_some()
    }

    pub fn dean(&self, key: &str) -> Option<&Member> {
        self.genesis.deans.iter().find(|m| m.public_key == key)
    }

    pub fn is_dean(&self, key: &str) -> bool {
        self.dean(key).is_some()
    }

    /// Ведёт ли преподаватель `key` предмет `subject`.
    pub fn teaches(&self, key: &str, subject: &str) -> bool {
        self.teacher(key)
            .is_some_and(|t| t.subjects.is_empty() || t.subjects.iter().any(|s| s == subject))
    }

    /// Предметы преподавателя (все, если в genesis список пуст).
    pub fn teacher_subjects(&self, key: &str) -> Vec<&Subject> {
        self.genesis.subjects.iter().filter(|s| self.teaches(key, &s.id)).collect()
    }

    pub fn parking(&self) -> &ParkingTariff {
        &self.parking
    }

    // ---------- предметы, магазин, семестр ----------

    pub fn subject(&self, id: &str) -> Option<&Subject> {
        self.genesis.subjects.iter().find(|s| s.id == id)
    }

    pub fn subject_name<'a>(&'a self, id: &'a str) -> &'a str {
        self.subject(id).map_or(id, |s| &s.name)
    }

    pub fn item(&self, id: &str) -> Option<&ShopItem> {
        self.shop.items.iter().find(|i| i.id == id)
    }

    pub fn item_name<'a>(&'a self, id: &'a str) -> &'a str {
        self.item(id).map_or(id, |i| &i.name)
    }

    /// К какой части семестра относится день `day` (номер дня от 1970-01-01):
    /// недели 1–7 — первая аттестация, 8–14 — вторая, дальше — финал.
    pub fn semester_part(&self, day: i64) -> SemesterPart {
        match (day - self.semester_start_day).div_euclid(7) {
            ..=6 => SemesterPart::Att1,
            7..=13 => SemesterPart::Att2,
            _ => SemesterPart::Final,
        }
    }
}

/// Идентификатор предмета, товара или пары: 1–40 символов `a-z 0-9 - _`.
/// Такие строки безопасно вставлять в подписываемые строки через `|`.
pub fn is_valid_id(id: &str) -> bool {
    (1..=40).contains(&id.len())
        && id.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'_')
}

// ---------- node.toml ----------

/// Содержимое `node.toml`. Относительные пути считаются от каталога,
/// где лежит сам `node.toml`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct NodeToml {
    port: u16,
    #[serde(default = "default_bind")]
    bind: String,
    data_dir: PathBuf,
    genesis: PathBuf,
    shop: PathBuf,
    validator_key: Option<PathBuf>,
    teacher_key: Option<PathBuf>,
    dean_key: Option<PathBuf>,
    #[serde(default)]
    peers: Vec<String>,
    admin_password: Option<String>,
    public_url: Option<String>,
}

fn default_bind() -> String {
    "127.0.0.1".into()
}

#[derive(Debug, Clone)]
pub struct NodeConfig {
    pub port: u16,
    pub bind: String,
    pub data_dir: PathBuf,
    pub genesis: PathBuf,
    pub shop: PathBuf,
    /// Ключ валидатора. Без него узел хранит цепочку, но блоки не собирает.
    pub validator_key: Option<PathBuf>,
    /// Ключ преподавателя. Нужен для панели: узел подписывает им
    /// регистрации, посещения и оценки.
    pub teacher_key: Option<PathBuf>,
    /// Ключ учебной части деканата: вторая подпись под исправлениями оценок
    /// и переносами на новый телефон. В демо лежит на том же узле, что и панель.
    pub dean_key: Option<PathBuf>,
    pub peers: Vec<String>,
    pub admin_password: Option<String>,
    /// Внешний HTTPS-адрес (туннель). Из него собираются ссылки в QR-кодах.
    pub public_url: Option<String>,
}

impl NodeConfig {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let text = fs::read_to_string(path)
            .with_context(|| format!("не удалось прочитать {}", path.display()))?;
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        let raw: NodeToml =
            toml::from_str(text).with_context(|| format!("{} заполнен неверно", path.display()))?;
        let base = path.parent().unwrap_or(Path::new(""));
        let resolve = |p: PathBuf| if p.is_absolute() { p } else { base.join(p) };
        if raw.teacher_key.is_some() && raw.admin_password.as_deref().unwrap_or("").is_empty() {
            bail!("{}: для панели преподавателя нужен admin_password", path.display());
        }
        Ok(NodeConfig {
            port: raw.port,
            bind: raw.bind,
            data_dir: resolve(raw.data_dir),
            genesis: resolve(raw.genesis),
            shop: resolve(raw.shop),
            validator_key: raw.validator_key.map(resolve),
            teacher_key: raw.teacher_key.map(resolve),
            dean_key: raw.dean_key.map(resolve),
            peers: raw.peers,
            admin_password: raw.admin_password,
            public_url: raw.public_url.map(|u| u.trim_end_matches('/').to_owned()),
        })
    }
}

pub fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> anyhow::Result<T> {
    let text = fs::read_to_string(path)
        .with_context(|| format!("не удалось прочитать {}", path.display()))?;
    // Блокнот и PowerShell 5.1 иногда сохраняют UTF-8 с BOM — пропускаем его.
    let json = text.strip_prefix('\u{feff}').unwrap_or(&text);
    serde_json::from_str(json).with_context(|| format!("{} — некорректный JSON", path.display()))
}
