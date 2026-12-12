//! Файлы узла в его каталоге данных.
//!
//! - `chain.json` — цепочка, сохраняется после каждого блока;
//! - `students.json` — заявки на регистрацию: ключ → имя и номер студенческого
//!   (имена в цепочку не пишутся);
//! - `issued.json` — заказы, отмеченные «Выдано» (вне блокчейна);
//! - `parking.json` — госномера к оплатам парковки (вне блокчейна);
//! - `corrections.json` — заявки на исправление оценок, ждущие деканата.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Context;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::block::Block;
use crate::chain::Blockchain;
use crate::config::ChainConfig;
use crate::transaction::SemesterPart;
use crate::transcript::Profile;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StudentInfo {
    pub name: String,
    pub student_id: String,
    pub requested_at: u64,
    /// Группа, ЕНТ и прошлые семестры. В цепочке — только их хеш.
    #[serde(default, skip_serializing_if = "Profile::is_empty")]
    pub profile: Profile,
}

pub type Students = BTreeMap<String, StudentInfo>;

/// Талон парковки: госномер к оплате. Хранится только у узла, принявшего
/// оплату, — в цепочке госномеров нет.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParkingTicket {
    pub plate: String,
    /// Когда узел принял оплату. Парковка считается с этого момента.
    pub paid_at: u64,
}

/// id транзакции оплаты → талон.
pub type ParkingTickets = BTreeMap<String, ParkingTicket>;

/// Заявка на исправление оценки: преподаватель уже подписал, деканат ещё нет.
/// Живёт вне цепочки, пока деканат её не одобрит или не отклонит.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CorrectionRequest {
    pub id: String,
    pub student: String,
    pub subject: String,
    pub part: SemesterPart,
    pub old_points: u32,
    pub new_points: u32,
    pub revision: u32,
    pub reason: String,
    pub teacher: String,
    pub teacher_signature: String,
    pub created_at: u64,
}

#[derive(Debug, Clone)]
pub struct Storage {
    dir: PathBuf,
}

impl Storage {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Storage { dir: dir.into() }
    }

    pub fn chain_path(&self) -> PathBuf {
        self.dir.join("chain.json")
    }

    fn students_path(&self) -> PathBuf {
        self.dir.join("students.json")
    }

    fn issued_path(&self) -> PathBuf {
        self.dir.join("issued.json")
    }

    fn parking_path(&self) -> PathBuf {
        self.dir.join("parking.json")
    }

    pub fn load_parking(&self) -> anyhow::Result<ParkingTickets> {
        Ok(read_json(&self.parking_path())?.unwrap_or_default())
    }

    pub fn save_parking(&self, tickets: &ParkingTickets) -> anyhow::Result<()> {
        write_json(&self.parking_path(), tickets)
    }

    fn corrections_path(&self) -> PathBuf {
        self.dir.join("corrections.json")
    }

    pub fn load_corrections(&self) -> anyhow::Result<Vec<CorrectionRequest>> {
        Ok(read_json(&self.corrections_path())?.unwrap_or_default())
    }

    pub fn save_corrections(&self, requests: &[CorrectionRequest]) -> anyhow::Result<()> {
        write_json(&self.corrections_path(), requests)
    }

    /// Читает блоки без проверки. `None`, если файла ещё нет.
    pub fn read_blocks(&self) -> anyhow::Result<Option<Vec<Block>>> {
        read_json(&self.chain_path())
    }

    /// Загружает и проверяет цепочку. Если файла нет — цепочка из genesis.
    pub fn load_chain(&self, config: Arc<ChainConfig>, now: u64) -> anyhow::Result<Blockchain> {
        match self.read_blocks()? {
            Some(blocks) => Blockchain::from_blocks(blocks, config, now).with_context(|| {
                format!(
                    "{} не прошёл проверку (подробности: `chain validate`)",
                    self.chain_path().display()
                )
            }),
            None => Ok(Blockchain::new(config)),
        }
    }

    pub fn save_chain(&self, chain: &Blockchain) -> anyhow::Result<()> {
        write_json(&self.chain_path(), chain.blocks())
    }

    /// Откладывает испорченный `chain.json` в сторону, чтобы узел мог начать
    /// заново и забрать цепочку у соседей. Возвращает новое имя файла.
    pub fn set_aside_chain(&self) -> anyhow::Result<PathBuf> {
        let target = self.dir.join("chain.broken.json");
        fs::rename(self.chain_path(), &target)
            .with_context(|| format!("не удалось переименовать {}", self.chain_path().display()))?;
        Ok(target)
    }

    pub fn load_students(&self) -> anyhow::Result<Students> {
        Ok(read_json(&self.students_path())?.unwrap_or_default())
    }

    pub fn save_students(&self, students: &Students) -> anyhow::Result<()> {
        write_json(&self.students_path(), students)
    }

    pub fn load_issued(&self) -> anyhow::Result<BTreeSet<String>> {
        Ok(read_json(&self.issued_path())?.unwrap_or_default())
    }

    pub fn save_issued(&self, issued: &BTreeSet<String>) -> anyhow::Result<()> {
        write_json(&self.issued_path(), issued)
    }
}

fn read_json<T: DeserializeOwned>(path: &Path) -> anyhow::Result<Option<T>> {
    match fs::metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        _ => crate::config::read_json(path).map(Some),
    }
}

/// Пишет во временный файл и переименовывает его: так при сбое на диске
/// остаётся либо старая, либо новая версия, но не обрывок.
pub fn write_json<T: Serialize + ?Sized>(path: &Path, value: &T) -> anyhow::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        fs::create_dir_all(dir).with_context(|| format!("не удалось создать каталог {}", dir.display()))?;
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_string_pretty(value)?)
        .with_context(|| format!("не удалось записать {}", tmp.display()))?;
    fs::rename(&tmp, path).with_context(|| format!("не удалось записать {}", path.display()))
}
