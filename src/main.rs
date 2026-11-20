use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use anyhow::{anyhow, bail};
use clap::{Parser, Subcommand};

use blockchain::block::Block;
use blockchain::node::{self, NodeConfig};
use blockchain::storage::Storage;
use blockchain::transaction::Transaction;
use blockchain::validation::{validate_chain, validate_tx};
use blockchain::wallet::{Wallet, is_valid_address};
use blockchain::{DIFFICULTY, MINING_REWARD};

#[derive(Parser)]
#[command(name = "blockchain", version, about = "Учебный блокчейн: Proof of Work и подписанные переводы")]
struct Cli {
    /// Каталог, где лежат chain.json и mempool.json
    #[arg(long, global = true, default_value = ".")]
    data_dir: PathBuf,

    /// Файл кошелька
    #[arg(long, global = true, default_value = "wallet.json")]
    wallet: PathBuf,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Работа с кошельком
    #[command(subcommand)]
    Wallet(WalletCommand),
    /// Узнать баланс (по умолчанию — своего кошелька)
    Balance {
        /// Адрес (публичный ключ в hex)
        address: Option<String>,
    },
    /// Поставить перевод в очередь
    Send {
        /// Адрес получателя
        to: String,
        /// Сумма
        amount: u64,
    },
    /// Добыть блок с переводами из очереди
    Mine,
    /// Работа с цепочкой
    #[command(subcommand)]
    Chain(ChainCommand),
    /// Сетевой узел
    #[command(subcommand)]
    Node(NodeCommand),
}

#[derive(Subcommand)]
enum WalletCommand {
    /// Создать кошелёк
    New {
        /// Перезаписать существующий файл кошелька
        #[arg(long)]
        force: bool,
    },
    /// Показать адрес
    Address,
}

#[derive(Subcommand)]
enum ChainCommand {
    /// Вывести цепочку
    Show,
    /// Проверить цепочку
    Validate,
}

#[derive(Subcommand)]
enum NodeCommand {
    /// Запустить узел с HTTP API
    Run {
        /// Порт HTTP-сервера
        #[arg(long)]
        port: u16,
        /// Соседи через запятую: 127.0.0.1:3001,127.0.0.1:3002
        #[arg(long, value_delimiter = ',')]
        peers: Vec<String>,
        /// Майнить блоки, награда — на адрес из --wallet
        #[arg(long)]
        mine: bool,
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
    let storage = Storage::new(&cli.data_dir);
    match cli.command {
        Command::Wallet(WalletCommand::New { force }) => {
            if cli.wallet.exists() && !force {
                bail!(
                    "{} уже существует; чтобы перезаписать его, добавьте --force",
                    cli.wallet.display()
                );
            }
            let wallet = Wallet::generate();
            wallet.save(&cli.wallet)?;
            println!("Кошелёк сохранён в {}", cli.wallet.display());
            println!("Адрес: {}", wallet.address());
        }

        Command::Wallet(WalletCommand::Address) => {
            println!("{}", Wallet::load(&cli.wallet)?.address());
        }

        Command::Balance { address } => {
            let address = match address {
                Some(a) => a,
                None => Wallet::load(&cli.wallet)?.address(),
            };
            if !is_valid_address(&address) {
                bail!("неверный адрес: ожидается публичный ключ Ed25519, 64 hex-символа");
            }
            let chain = storage.load_chain(DIFFICULTY)?;
            let account = chain.account(&address);
            println!("Адрес:  {address}");
            println!("Баланс: {} монет", account.balance);
            let queue = storage.load_mempool()?;
            let pending = chain.pending_state(&queue).get(&address).copied().unwrap_or_default();
            if pending.balance != account.balance {
                println!("С учётом очереди переводов: {} монет", pending.balance);
            }
        }

        Command::Send { to, amount } => {
            if !is_valid_address(&to) {
                bail!("неверный адрес получателя: ожидается публичный ключ Ed25519, 64 hex-символа");
            }
            let wallet = Wallet::load(&cli.wallet)?;
            let chain = storage.load_chain(DIFFICULTY)?;
            let mut queue = storage.load_mempool()?;

            // nonce и баланс считаем с учётом переводов, которые уже ждут в очереди.
            let state = chain.pending_state(&queue);
            let from = wallet.address();
            let nonce = state.get(&from).map_or(0, |a| a.nonce) + 1;
            let tx = wallet.transfer(&to, amount, nonce);
            validate_tx(&tx, &state).map_err(|e| anyhow!("перевод отклонён: {e}"))?;

            queue.push(tx);
            storage.save_mempool(&queue)?;
            println!(
                "Перевод {amount} монет → {} поставлен в очередь (nonce {nonce}). В очереди: {}",
                short(&to),
                queue.len()
            );
        }

        Command::Mine => {
            let wallet = Wallet::load(&cli.wallet)?;
            let mut chain = storage.load_chain(DIFFICULTY)?;
            let mut queue = storage.load_mempool()?;
            println!(
                "Майнинг блока #{} (сложность {}, переводов в очереди: {})...",
                chain.tip().index + 1,
                chain.difficulty(),
                queue.len()
            );
            let started = Instant::now();
            let mined = chain.mine_block(&wallet.address(), &mut queue);
            storage.save_chain(&chain)?;
            storage.save_mempool(&queue)?;

            for (tx, error) in &mined.rejected {
                println!("  отклонён: {} — {error}", describe_tx(tx));
            }
            let block = &mined.block;
            println!(
                "Блок #{} добыт за {:.1} с: nonce {}, hash {}",
                block.index,
                started.elapsed().as_secs_f64(),
                block.nonce,
                block.hash
            );
            println!(
                "Переводов в блоке: {}, награда {MINING_REWARD} монет → {}",
                block.transactions.len() - 1,
                short(&wallet.address())
            );
        }

        Command::Chain(ChainCommand::Show) => {
            let blocks = match storage.read_blocks()? {
                Some(blocks) => blocks,
                None => vec![Block::genesis()],
            };
            print_chain(&blocks);
        }

        Command::Chain(ChainCommand::Validate) => {
            let Some(blocks) = storage.read_blocks()? else {
                bail!("{} не найден", storage.chain_path().display());
            };
            validate_chain(&blocks, DIFFICULTY)?;
            println!("Цепочка корректна: блоков {}", blocks.len());
        }

        Command::Node(NodeCommand::Run { port, peers, mine }) => {
            let miner = if mine { Some(Wallet::load(&cli.wallet)?.address()) } else { None };
            let runtime = tokio::runtime::Runtime::new()?;
            runtime.block_on(node::run(NodeConfig {
                port,
                peers,
                storage,
                miner,
                difficulty: DIFFICULTY,
            }))?;
        }
    }
    Ok(())
}

fn print_chain(blocks: &[Block]) {
    for block in blocks {
        println!("Блок #{}", block.index);
        println!("  время:     {}", format_timestamp(block.timestamp));
        println!("  prev_hash: {}", block.prev_hash);
        println!("  hash:      {}", block.hash);
        println!("  nonce:     {}", block.nonce);
        if block.transactions.is_empty() {
            println!("  транзакций нет");
        }
        for tx in &block.transactions {
            println!("  - {}", describe_tx(tx));
        }
        println!();
    }
}

fn describe_tx(tx: &Transaction) -> String {
    match &tx.from {
        None => format!("coinbase → {}: {} монет", short(&tx.to), tx.amount),
        Some(from) => format!(
            "{} → {}: {} монет (nonce {})",
            short(from),
            short(&tx.to),
            tx.amount,
            tx.nonce
        ),
    }
}

/// Сокращает длинный адрес до `abcd1234…ef01`.
fn short(address: &str) -> String {
    if address.len() > 16 && address.is_ascii() {
        format!("{}…{}", &address[..8], &address[address.len() - 4..])
    } else {
        address.to_owned()
    }
}

/// Секунды Unix → `YYYY-MM-DD HH:MM:SS UTC` (алгоритм days-from-civil наоборот).
fn format_timestamp(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02} UTC",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}
