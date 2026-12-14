use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, bail};
use clap::{Parser, Subcommand};

use unicoin::block::Block;
use unicoin::config::{
    ChainConfig, DEFAULT_CREDITS, Genesis, Member, NodeConfig, ROLES, RoleHolder, Shop, Subject, Teacher, read_json,
};
use unicoin::keys::KeyPair;
use unicoin::short;
use unicoin::storage::{Storage, write_json};
use unicoin::time::{format_timestamp, parse_date, unix_now};
use unicoin::transaction::{Mark, Transaction, TxPayload, case_id};
use unicoin::validation::validate_chain;

#[derive(Parser)]
#[command(name = "unicoin", version, about = "UniCoin: учебная модель цифрового тенге и смарт-контрактов для университета")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Создать ключ: валидатора, преподавателя, ректората, бухгалтерии…
    Keygen {
        /// Имя владельца: «Деканат», «Школа», «Иванова И. И.»
        #[arg(long)]
        name: String,
        /// Куда сохранить ключ
        #[arg(long)]
        out: PathBuf,
        /// Перезаписать существующий файл
        #[arg(long)]
        force: bool,
    },
    /// Собрать genesis.json из ключей (и shop.json рядом, если его нет)
    Genesis {
        /// Файлы ключей валидаторов, в порядке очереди слотов
        #[arg(long = "validator", required = true)]
        validators: Vec<PathBuf>,
        /// Ключ преподавателя и его предметы: keys/t.json=pp1,db.
        /// Без списка предметов — все предметы
        #[arg(long = "teacher")]
        teachers: Vec<String>,
        /// Ключи офиса регистратора (вторая подпись под исправлением оценки)
        #[arg(long = "dean")]
        deans: Vec<PathBuf>,
        /// Роль и её ключ: rector=keys/rector.json. Роли: issuer, rector,
        /// accountant, merchant, dorm, library, military, election
        #[arg(long = "role")]
        roles: Vec<String>,
        /// Предмет: id=Название или id=Название:кредиты, например pp1=PP1:5
        #[arg(long = "subject", required = true)]
        subjects: Vec<String>,
        /// Первый день семестра, YYYY-MM-DD
        #[arg(long)]
        semester_start: String,
        /// Длина слота, секунд
        #[arg(long, default_value_t = 5)]
        slot_seconds: u64,
        /// Время старта сети (секунды Unix). По умолчанию — сейчас
        #[arg(long)]
        network_start: Option<u64>,
        /// Сколько тенге стоит один балл
        #[arg(long, default_value_t = 20)]
        tenge_per_point: u64,
        /// Сколько тенге выпущено на счёт университета при старте сети
        #[arg(long, default_value_t = 0)]
        initial_issue: u64,
        #[arg(long, default_value = "genesis.json")]
        out: PathBuf,
        /// Каталог магазина: создаётся с ценами по умолчанию, если файла нет
        #[arg(long, default_value = "shop.json")]
        shop: PathBuf,
    },
    /// Сетевой узел
    #[command(subcommand)]
    Node(NodeCommand),
    /// Работа с цепочкой узла
    #[command(subcommand)]
    Chain(ChainCommand),
}

#[derive(Subcommand)]
enum NodeCommand {
    /// Запустить узел
    Run {
        #[arg(long)]
        config: PathBuf,
        /// Внешний HTTPS-адрес (например, туннеля cloudflared) для ссылок в QR
        #[arg(long)]
        public_url: Option<String>,
    },
}

#[derive(Subcommand)]
enum ChainCommand {
    /// Проверить chain.json узла от genesis до последнего блока
    Validate {
        #[arg(long)]
        config: PathBuf,
    },
    /// Вывести цепочку узла
    Show {
        #[arg(long)]
        config: PathBuf,
    },
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Ошибка: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> anyhow::Result<()> {
    match cli.command {
        Command::Keygen { name, out, force } => {
            if out.exists() && !force {
                bail!("{} уже существует; чтобы перезаписать его, добавьте --force", out.display());
            }
            let key = KeyPair::generate(&name);
            key.save(&out)?;
            println!("Ключ «{name}» сохранён в {}", out.display());
            println!("Публичный ключ: {}", key.public_key());
        }

        Command::Genesis {
            validators,
            teachers,
            deans,
            roles,
            subjects,
            semester_start,
            slot_seconds,
            network_start,
            tenge_per_point,
            initial_issue,
            out,
            shop,
        } => {
            let members = |paths: &[PathBuf]| {
                paths
                    .iter()
                    .map(|p| {
                        let key = KeyPair::load(p)?;
                        Ok(Member {
                            name: key.name().to_owned(),
                            public_key: key.public_key(),
                        })
                    })
                    .collect::<anyhow::Result<Vec<_>>>()
            };
            let validators = members(&validators)?;
            let deans = members(&deans)?;
            let teachers = teachers
                .iter()
                .map(|t| {
                    let (path, list) = t.split_once('=').unwrap_or((t, ""));
                    let key = KeyPair::load(Path::new(path))?;
                    Ok(Teacher {
                        name: key.name().to_owned(),
                        public_key: key.public_key(),
                        subjects: list
                            .split(',')
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned)
                            .collect(),
                    })
                })
                .collect::<anyhow::Result<Vec<_>>>()?;
            let roles = roles
                .iter()
                .map(|r| {
                    let (role, path) = r.split_once('=').context("роль задаётся как rector=keys/rector.json")?;
                    if !ROLES.iter().any(|(id, _)| *id == role) {
                        let known: Vec<&str> = ROLES.iter().map(|(id, _)| *id).collect();
                        bail!("неизвестная роль «{role}»; есть: {}", known.join(", "));
                    }
                    let key = KeyPair::load(Path::new(path))?;
                    Ok(RoleHolder {
                        role: role.to_owned(),
                        name: key.name().to_owned(),
                        public_key: key.public_key(),
                    })
                })
                .collect::<anyhow::Result<Vec<_>>>()?;
            let subjects = subjects
                .iter()
                .map(|s| {
                    let (id, rest) = s.split_once('=').context("предмет задаётся как id=Название")?;
                    let (name, credits) = match rest.rsplit_once(':') {
                        Some((name, c)) if c.trim().parse::<u32>().is_ok() => {
                            (name, c.trim().parse().expect("проверено выше"))
                        }
                        _ => (rest, DEFAULT_CREDITS),
                    };
                    Ok(Subject {
                        id: id.trim().to_owned(),
                        name: name.trim().to_owned(),
                        credits,
                    })
                })
                .collect::<anyhow::Result<Vec<_>>>()?;
            if parse_date(&semester_start).is_none() {
                bail!("--semester-start: ожидается дата YYYY-MM-DD");
            }
            // Старт сети выравниваем по границе слота: так номера слотов
            // в обозревателе получаются аккуратными.
            let start = network_start.unwrap_or_else(|| unix_now() / slot_seconds.max(1) * slot_seconds.max(1));
            let genesis = Genesis {
                network_start: start,
                slot_seconds,
                validators,
                teachers,
                deans,
                subjects,
                semester_start,
                tenge_per_point,
                roles,
                initial_issue,
            };
            if !shop.exists() {
                write_json(&shop, &Shop::default_catalog())?;
                println!("Каталог магазина записан в {}", shop.display());
            }
            ChainConfig::new(genesis.clone(), read_json(&shop)?)?;
            write_json(&out, &genesis)?;
            println!("genesis записан в {}", out.display());
            println!("Старт сети: {}, слот {} с", format_timestamp(start), slot_seconds);
            let order: Vec<_> = genesis.validators.iter().map(|v| v.name.as_str()).collect();
            println!("Очередь валидаторов: {}", order.join(" → "));
            println!("1 балл = {tenge_per_point} ₸, стартовый выпуск {initial_issue} ₸");
        }

        Command::Node(NodeCommand::Run { config, public_url }) => {
            let mut config = NodeConfig::load(&config)?;
            if let Some(url) = public_url {
                config.public_url = Some(url.trim_end_matches('/').to_owned());
            }
            let runtime = tokio::runtime::Runtime::new()?;
            runtime.block_on(unicoin::node::run(config))?;
        }

        Command::Chain(ChainCommand::Validate { config }) => {
            let (chain_config, blocks) = load_node_chain(&config)?;
            let state = validate_chain(&blocks, &chain_config, unix_now())?;
            println!(
                "Цепочка корректна: блоков {}, студентов {}, контрактов {}, дел {}",
                blocks.len(),
                state.students.len(),
                state.contracts.len(),
                state.cases.len()
            );
            println!(
                "Деньги сходятся: выпущено {} ₸, погашено {} ₸, на счетах и в контрактах {} ₸",
                state.ledger.issued,
                state.ledger.redeemed,
                state.ledger.sum() + state.locked_money()
            );
        }

        Command::Chain(ChainCommand::Show { config }) => {
            let (chain_config, blocks) = load_node_chain(&config)?;
            for block in &blocks {
                print_block(block, &chain_config);
            }
        }
    }
    Ok(())
}

fn load_node_chain(config_path: &Path) -> anyhow::Result<(ChainConfig, Vec<Block>)> {
    let config = NodeConfig::load(config_path)?;
    let chain_config = ChainConfig::load(&config.genesis, &config.shop)?;
    let storage = Storage::new(&config.data_dir);
    let Some(blocks) = storage.read_blocks()? else {
        bail!("{} не найден", storage.chain_path().display());
    };
    Ok((chain_config, blocks))
}

fn print_block(block: &Block, config: &ChainConfig) {
    let signer = if block.index == 0 {
        "genesis".to_owned()
    } else {
        config
            .validator(&block.validator)
            .map_or_else(|| short(&block.validator), |m| m.name.clone())
    };
    println!("Блок #{} · слот {} · {} · {signer}", block.index, block.slot, format_timestamp(block.timestamp));
    println!("  hash:      {}", block.hash);
    println!("  prev_hash: {}", block.prev_hash);
    for tx in &block.transactions {
        println!("  - {}", describe_tx(tx, config));
    }
    println!();
}

fn describe_tx(tx: &Transaction, config: &ChainConfig) -> String {
    match &tx.payload {
        TxPayload::RegisterStudent { student } => format!("RegisterStudent {}", short(student)),
        TxPayload::Attendance {
            subject, date, entries, ..
        } => {
            let manual = entries.iter().filter(|e| e.mark == Mark::Manual).count();
            format!(
                "Attendance {} {date}: {} студ. (вручную {manual})",
                config.subject_name(subject),
                entries.len()
            )
        }
        TxPayload::Grade {
            student,
            subject,
            part,
            points,
        } => format!(
            "Grade {} {} {}: {points}",
            short(student),
            config.subject_name(subject),
            part.as_str()
        ),
        TxPayload::Purchase { item, price, nonce } => format!(
            "Purchase {} {}: {price} ₸ (nonce {nonce})",
            short(&tx.signer),
            config.item_name(item)
        ),
        TxPayload::Parking { hours, price, nonce } => format!(
            "Parking {} {hours} ч: {price} ₸ (nonce {nonce})",
            short(&tx.signer)
        ),
        TxPayload::ProfileAnchor {
            student,
            profile_hash,
            version,
        } => format!(
            "ProfileAnchor {} v{version} → {}…",
            short(student),
            &profile_hash[..profile_hash.len().min(12)]
        ),
        TxPayload::GradeCorrection {
            student,
            subject,
            part,
            old_points,
            new_points,
            reason,
            ..
        } => format!(
            "GradeCorrection {} {} {}: {old_points} → {new_points} ({reason})",
            short(student),
            config.subject_name(subject),
            part.as_str()
        ),
        TxPayload::Assignment {
            id, subject, title, deadline,
        } => format!(
            "Assignment {id} {}: «{title}», дедлайн {}",
            config.subject_name(subject),
            format_timestamp(*deadline)
        ),
        TxPayload::Submission { assignment, file_hash } => format!(
            "Submission {} → {assignment}: файл {}…",
            short(&tx.signer),
            &file_hash[..file_hash.len().min(12)]
        ),
        TxPayload::MigrateStudent { old, new } => format!("MigrateStudent {} → {}", short(old), short(new)),
        TxPayload::Issue { amount, serial, basis } => format!("Issue №{serial}: +{amount} ₸ университету ({basis})"),
        TxPayload::Redeem { account, amount, .. } => format!("Redeem {}: −{amount} ₸", short(account)),
        TxPayload::Transfer { to, amount, .. } => format!("Transfer {} → {}: {amount} ₸", short(&tx.signer), short(to)),
        TxPayload::RegisterEmployee { employee } => format!("RegisterEmployee {}", short(employee)),
        TxPayload::DeployContract { id, code, .. } => format!("DeployContract {id}: {} строк кода", code.lines().count()),
        TxPayload::FundContract { contract, amount, .. } => format!("FundContract {contract}: {amount} ₸"),
        TxPayload::OpenCase { contract, .. } => {
            format!("OpenCase {contract} → дело {} ({})", case_id(&tx.id()), short(&tx.signer))
        }
        TxPayload::CallCase { case, action, .. } => format!("CallCase {case}: {action} ({})", short(&tx.signer)),
        TxPayload::RunDeadline { case, deadline } => {
            format!("RunDeadline {case}: срок {}", format_timestamp(*deadline))
        }
    }
}
