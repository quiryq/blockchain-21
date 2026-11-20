//! Хранение на диске: `chain.json` (цепочка) и `mempool.json` (очередь переводов).
//!
//! Очередь — обычный `Vec<Transaction>`. В файл она пишется потому, что
//! каждая команда CLI — отдельный запуск программы, и `send` должен
//! передать перевод следующему `mine`.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Context;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::block::Block;
use crate::chain::Blockchain;
use crate::transaction::Transaction;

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

    pub fn mempool_path(&self) -> PathBuf {
        self.dir.join("mempool.json")
    }

    /// Читает блоки без проверки. `None`, если файла ещё нет.
    pub fn read_blocks(&self) -> anyhow::Result<Option<Vec<Block>>> {
        read_json(&self.chain_path())
    }

    /// Загружает цепочку и проверяет её через `validate_chain()`.
    /// Если файла нет, создаёт цепочку из genesis-блока и сохраняет её.
    pub fn load_chain(&self, difficulty: usize) -> anyhow::Result<Blockchain> {
        match self.read_blocks()? {
            Some(blocks) => Blockchain::from_blocks(blocks, difficulty).with_context(|| {
                format!(
                    "{} не прошёл проверку (подробности: `chain validate`)",
                    self.chain_path().display()
                )
            }),
            None => {
                let chain = Blockchain::new(difficulty);
                self.save_chain(&chain)?;
                Ok(chain)
            }
        }
    }

    pub fn save_chain(&self, chain: &Blockchain) -> anyhow::Result<()> {
        write_json(&self.chain_path(), chain.blocks())
    }

    pub fn load_mempool(&self) -> anyhow::Result<Vec<Transaction>> {
        Ok(read_json(&self.mempool_path())?.unwrap_or_default())
    }

    pub fn save_mempool(&self, queue: &[Transaction]) -> anyhow::Result<()> {
        write_json(&self.mempool_path(), queue)
    }
}

fn read_json<T: DeserializeOwned>(path: &Path) -> anyhow::Result<Option<T>> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("не удалось прочитать {}", path.display())),
    };
    // Блокнот и PowerShell 5.1 иногда сохраняют UTF-8 с BOM — пропускаем его.
    let json = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let value = serde_json::from_str(json)
        .with_context(|| format!("{} — некорректный JSON", path.display()))?;
    Ok(Some(value))
}

/// Пишет во временный файл и переименовывает его: так при сбое на диске
/// остаётся либо старая, либо новая версия, но не обрывок.
fn write_json<T: Serialize + ?Sized>(path: &Path, value: &T) -> anyhow::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        fs::create_dir_all(dir)
            .with_context(|| format!("не удалось создать каталог {}", dir.display()))?;
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_string_pretty(value)?)
        .with_context(|| format!("не удалось записать {}", tmp.display()))?;
    fs::rename(&tmp, path).with_context(|| format!("не удалось записать {}", path.display()))
}
