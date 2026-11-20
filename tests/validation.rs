//! Тесты правил валидации. Каждое правило из ТЗ проверяется отдельным тестом.
//! Сложность в тестах маленькая, чтобы майнинг занимал миллисекунды.

use blockchain::MINING_REWARD;
use blockchain::block::{Block, hash_meets_difficulty};
use blockchain::chain::Blockchain;
use blockchain::storage::Storage;
use blockchain::transaction::Transaction;
use blockchain::validation::{BlockError, ChainError, TxError, validate_block, validate_chain, validate_tx};
use blockchain::wallet::Wallet;

const D: usize = 2;

/// Цепочка, где у Алисы 50 монет (она добыла блок #1), и кошелёк Боба.
fn funded() -> (Blockchain, Wallet, Wallet) {
    let alice = Wallet::generate();
    let bob = Wallet::generate();
    let mut chain = Blockchain::new(D);
    chain.mine_block(&alice.address(), &mut Vec::new());
    (chain, alice, bob)
}

/// Добывает блок поверх вершины цепочки с произвольным набором транзакций.
fn mine_on(chain: &Blockchain, transactions: Vec<Transaction>) -> Block {
    let tip = chain.tip();
    Block::mine(tip.index + 1, tip.hash.clone(), transactions, D, || false).unwrap()
}

fn coinbase_for(chain: &Blockchain, miner: &Wallet) -> Transaction {
    Transaction::coinbase(&miner.address(), chain.tip().index + 1)
}

fn block_error(chain: &Blockchain, block: &Block) -> BlockError {
    validate_block(block, chain.tip(), &chain.balances(), D).unwrap_err()
}

// ---------- validate_tx ----------

#[test]
fn valid_transfer_is_accepted() {
    let (chain, alice, bob) = funded();
    let tx = alice.transfer(&bob.address(), 10, 1);
    assert_eq!(validate_tx(&tx, &chain.balances()), Ok(()));
}

#[test]
fn tx_signed_by_someone_else_is_rejected() {
    let (chain, alice, bob) = funded();
    // Боб пытается потратить деньги Алисы, подписав перевод своим ключом.
    let mut tx = Transaction::new(&alice.address(), &bob.address(), 10, 1);
    tx.sign(bob.signing_key());
    assert_eq!(validate_tx(&tx, &chain.balances()), Err(TxError::InvalidSignature));
}

#[test]
fn tx_modified_after_signing_is_rejected() {
    let (chain, alice, bob) = funded();
    let mut tx = alice.transfer(&bob.address(), 10, 1);
    tx.amount = 40;
    assert_eq!(validate_tx(&tx, &chain.balances()), Err(TxError::InvalidSignature));
}

#[test]
fn unsigned_tx_is_rejected() {
    let (chain, alice, bob) = funded();
    let tx = Transaction::new(&alice.address(), &bob.address(), 10, 1);
    assert_eq!(validate_tx(&tx, &chain.balances()), Err(TxError::InvalidSignature));
}

#[test]
fn tx_without_enough_funds_is_rejected() {
    let (chain, alice, bob) = funded();
    let tx = alice.transfer(&bob.address(), MINING_REWARD + 1, 1);
    assert_eq!(
        validate_tx(&tx, &chain.balances()),
        Err(TxError::InsufficientFunds { balance: MINING_REWARD, amount: MINING_REWARD + 1 })
    );
    // У Боба денег нет вовсе.
    let tx = bob.transfer(&alice.address(), 1, 1);
    assert_eq!(
        validate_tx(&tx, &chain.balances()),
        Err(TxError::InsufficientFunds { balance: 0, amount: 1 })
    );
}

#[test]
fn replayed_nonce_is_rejected() {
    let (mut chain, alice, bob) = funded();
    let tx = alice.transfer(&bob.address(), 10, 1);
    chain.mine_block(&alice.address(), &mut vec![tx.clone()]);
    // Та же транзакция второй раз.
    assert_eq!(
        validate_tx(&tx, &chain.balances()),
        Err(TxError::InvalidNonce { expected: 2, got: 1 })
    );
}

#[test]
fn skipped_nonce_is_rejected() {
    let (chain, alice, bob) = funded();
    let tx = alice.transfer(&bob.address(), 10, 3);
    assert_eq!(
        validate_tx(&tx, &chain.balances()),
        Err(TxError::InvalidNonce { expected: 1, got: 3 })
    );
}

#[test]
fn zero_amount_is_rejected() {
    let (chain, alice, bob) = funded();
    let tx = alice.transfer(&bob.address(), 0, 1);
    assert_eq!(validate_tx(&tx, &chain.balances()), Err(TxError::ZeroAmount));
}

#[test]
fn invalid_recipient_is_rejected() {
    let (chain, alice, _) = funded();
    let tx = alice.transfer("nobody", 10, 1);
    assert_eq!(validate_tx(&tx, &chain.balances()), Err(TxError::InvalidRecipient));
}

#[test]
fn coinbase_is_not_a_regular_tx() {
    let (chain, alice, _) = funded();
    let tx = Transaction::coinbase(&alice.address(), 2);
    assert_eq!(validate_tx(&tx, &chain.balances()), Err(TxError::UnexpectedCoinbase));
}

// ---------- validate_block ----------

#[test]
fn valid_block_is_accepted() {
    let (mut chain, alice, bob) = funded();
    let block = mine_on(&chain, vec![coinbase_for(&chain, &bob), alice.transfer(&bob.address(), 10, 1)]);
    chain.add_block(block).unwrap();
    assert_eq!(chain.account(&alice.address()).balance, 40);
    assert_eq!(chain.account(&bob.address()).balance, MINING_REWARD + 10);
}

#[test]
fn block_with_wrong_index_is_rejected() {
    let (chain, alice, _) = funded();
    let tip = chain.tip();
    let coinbase = Transaction::coinbase(&alice.address(), tip.index + 2);
    let block = Block::mine(tip.index + 2, tip.hash.clone(), vec![coinbase], D, || false).unwrap();
    assert_eq!(block_error(&chain, &block), BlockError::InvalidIndex { expected: 2, got: 3 });
}

#[test]
fn block_with_wrong_prev_hash_is_rejected() {
    let (chain, alice, _) = funded();
    let tip = chain.tip();
    let coinbase = coinbase_for(&chain, &alice);
    let block = Block::mine(tip.index + 1, "ff".repeat(32), vec![coinbase], D, || false).unwrap();
    assert_eq!(block_error(&chain, &block), BlockError::InvalidPrevHash);
}

#[test]
fn block_with_tampered_data_is_rejected() {
    let (chain, alice, bob) = funded();
    let mut block = mine_on(&chain, vec![coinbase_for(&chain, &alice), alice.transfer(&bob.address(), 10, 1)]);
    block.transactions[1].amount = 20;
    assert!(matches!(block_error(&chain, &block), BlockError::InvalidHash { .. }));
}

#[test]
fn block_without_proof_of_work_is_rejected() {
    let (chain, alice, _) = funded();
    let mut block = mine_on(&chain, vec![coinbase_for(&chain, &alice)]);
    // Хеш посчитан честно, но с nonce, при котором PoW не выполнен.
    loop {
        block.nonce += 1;
        block.hash = block.calculate_hash();
        if !hash_meets_difficulty(&block.hash, D) {
            break;
        }
    }
    assert_eq!(block_error(&chain, &block), BlockError::InsufficientWork { difficulty: D });
}

#[test]
fn block_without_coinbase_is_rejected() {
    let (chain, alice, bob) = funded();
    let empty = mine_on(&chain, vec![]);
    assert_eq!(block_error(&chain, &empty), BlockError::MissingCoinbase);

    let only_transfer = mine_on(&chain, vec![alice.transfer(&bob.address(), 10, 1)]);
    assert_eq!(block_error(&chain, &only_transfer), BlockError::MissingCoinbase);
}

#[test]
fn coinbase_must_be_first() {
    let (chain, alice, bob) = funded();
    let block = mine_on(&chain, vec![alice.transfer(&bob.address(), 10, 1), coinbase_for(&chain, &alice)]);
    assert_eq!(block_error(&chain, &block), BlockError::MissingCoinbase);
}

#[test]
fn block_with_two_coinbases_is_rejected() {
    let (chain, alice, _) = funded();
    let block = mine_on(&chain, vec![coinbase_for(&chain, &alice), coinbase_for(&chain, &alice)]);
    assert_eq!(block_error(&chain, &block), BlockError::ExtraCoinbase { position: 1 });
}

#[test]
fn coinbase_with_wrong_reward_is_rejected() {
    let (chain, alice, _) = funded();
    let mut coinbase = coinbase_for(&chain, &alice);
    coinbase.amount = 1000;
    let block = mine_on(&chain, vec![coinbase]);
    assert_eq!(
        block_error(&chain, &block),
        BlockError::CoinbaseAmount { expected: MINING_REWARD, got: 1000 }
    );
}

#[test]
fn malformed_coinbase_is_rejected() {
    let (chain, alice, _) = funded();

    let mut wrong_nonce = coinbase_for(&chain, &alice);
    wrong_nonce.nonce = 99;
    let block = mine_on(&chain, vec![wrong_nonce]);
    assert!(matches!(block_error(&chain, &block), BlockError::CoinbaseMalformed(_)));

    let mut signed = coinbase_for(&chain, &alice);
    signed.signature = Some("00".repeat(64));
    let block = mine_on(&chain, vec![signed]);
    assert!(matches!(block_error(&chain, &block), BlockError::CoinbaseMalformed(_)));
}

#[test]
fn block_with_invalid_tx_is_rejected() {
    let (chain, alice, bob) = funded();
    let block = mine_on(&chain, vec![coinbase_for(&chain, &bob), bob.transfer(&alice.address(), 500, 1)]);
    assert_eq!(
        block_error(&chain, &block),
        BlockError::InvalidTransaction {
            position: 1,
            error: TxError::InsufficientFunds { balance: MINING_REWARD, amount: 500 },
        }
    );
}

#[test]
fn double_spend_inside_one_block_is_rejected() {
    let (chain, alice, bob) = funded();
    // Оба перевода по отдельности корректны, но вместе тратят больше 50.
    let block = mine_on(
        &chain,
        vec![
            coinbase_for(&chain, &bob),
            alice.transfer(&bob.address(), 30, 1),
            alice.transfer(&bob.address(), 30, 2),
        ],
    );
    assert_eq!(
        block_error(&chain, &block),
        BlockError::InvalidTransaction {
            position: 2,
            error: TxError::InsufficientFunds { balance: 20, amount: 30 },
        }
    );
}

// ---------- validate_chain ----------

#[test]
fn valid_chain_passes() {
    let (mut chain, alice, bob) = funded();
    chain.mine_block(&alice.address(), &mut vec![alice.transfer(&bob.address(), 10, 1)]);
    let balances = validate_chain(chain.blocks(), D).unwrap();
    assert_eq!(balances[&alice.address()].balance, 90);
    assert_eq!(balances[&bob.address()].balance, 10);
}

#[test]
fn tampered_amount_is_reported_with_block_number() {
    let (mut chain, alice, bob) = funded();
    chain.mine_block(&alice.address(), &mut vec![alice.transfer(&bob.address(), 10, 1)]);
    chain.mine_block(&alice.address(), &mut Vec::new());

    let mut blocks = chain.blocks().to_vec();
    blocks[2].transactions[1].amount = 45;
    let err = validate_chain(&blocks, D).unwrap_err();
    assert!(matches!(
        err,
        ChainError::InvalidBlock { position: 2, error: BlockError::InvalidHash { .. } }
    ));
    assert!(err.to_string().starts_with("блок #2 испорчен"));
}

#[test]
fn recomputed_hash_breaks_the_next_link() {
    let (mut chain, alice, _) = funded();
    chain.mine_block(&alice.address(), &mut Vec::new());
    chain.mine_block(&alice.address(), &mut Vec::new());

    // Подделали блок #1 и честно пересчитали его хеш, но PoW заново не делали.
    let mut blocks = chain.blocks().to_vec();
    blocks[1].timestamp += 1;
    blocks[1].hash = blocks[1].calculate_hash();
    let err = validate_chain(&blocks, D).unwrap_err();
    // Либо хеш не удовлетворяет сложности, либо (если повезло) рвётся связь с блоком #2.
    assert!(matches!(
        err,
        ChainError::InvalidBlock { position: 1, error: BlockError::InsufficientWork { .. } }
            | ChainError::InvalidBlock { position: 2, error: BlockError::InvalidPrevHash }
    ));
}

#[test]
fn tampered_genesis_is_rejected() {
    let (chain, _, _) = funded();
    let mut blocks = chain.blocks().to_vec();
    blocks[0].timestamp = 1;
    assert_eq!(validate_chain(&blocks, D), Err(ChainError::InvalidGenesis));
}

#[test]
fn empty_chain_is_rejected() {
    assert_eq!(validate_chain(&[], D), Err(ChainError::Empty));
}

// ---------- майнинг, длиннейшая цепочка, сохранение ----------

#[test]
fn mine_block_drops_invalid_transactions() {
    let (mut chain, alice, bob) = funded();
    let mut queue = vec![
        alice.transfer(&bob.address(), 10, 1),
        alice.transfer(&bob.address(), 10, 1), // повтор nonce
        bob.transfer(&alice.address(), 1000, 1), // нет денег
    ];
    let mined = chain.mine_block(&alice.address(), &mut queue);
    assert!(queue.is_empty());
    assert_eq!(mined.block.transactions.len(), 2);
    assert_eq!(mined.rejected.len(), 2);
    assert!(hash_meets_difficulty(&mined.block.hash, D));
}

#[test]
fn longer_valid_chain_replaces_shorter() {
    let (short_chain, alice, _) = funded();
    let mut long_chain = short_chain.clone();
    long_chain.mine_block(&alice.address(), &mut Vec::new());

    let mut ours = short_chain.clone();
    assert_eq!(ours.replace_if_longer(long_chain.blocks().to_vec()), Ok(true));
    assert_eq!(ours.blocks().len(), 3);
    // Короче или такой же длины — не берём.
    assert_eq!(ours.replace_if_longer(short_chain.blocks().to_vec()), Ok(false));
}

#[test]
fn longer_but_invalid_chain_is_rejected() {
    let (mut ours, alice, _) = funded();
    let mut theirs = ours.clone();
    theirs.mine_block(&alice.address(), &mut Vec::new());
    let mut blocks = theirs.blocks().to_vec();
    blocks[2].transactions[0].amount = 1_000_000;
    assert!(ours.replace_if_longer(blocks).is_err());
    assert_eq!(ours.blocks().len(), 2);
}

#[test]
fn chain_survives_save_and_load() {
    let dir = tempfile::tempdir().unwrap();
    let storage = Storage::new(dir.path());
    let (chain, _, _) = funded();
    storage.save_chain(&chain).unwrap();
    let loaded = storage.load_chain(D).unwrap();
    assert_eq!(loaded.blocks(), chain.blocks());
}

#[test]
fn tampered_file_fails_to_load() {
    let dir = tempfile::tempdir().unwrap();
    let storage = Storage::new(dir.path());
    let (chain, _, _) = funded();
    storage.save_chain(&chain).unwrap();

    let path = storage.chain_path();
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.replace("\"amount\": 50", "\"amount\": 5000")).unwrap();
    assert!(storage.load_chain(D).is_err());
}

#[test]
fn end_to_end_scenario() {
    // Два кошелька → mine → send → mine → балансы сходятся.
    let alice = Wallet::generate();
    let bob = Wallet::generate();
    let mut chain = Blockchain::new(D);

    chain.mine_block(&alice.address(), &mut Vec::new());
    assert_eq!(chain.account(&alice.address()).balance, 50);

    let mut queue = vec![alice.transfer(&bob.address(), 20, 1)];
    chain.mine_block(&alice.address(), &mut queue);

    assert_eq!(chain.account(&alice.address()).balance, 80);
    assert_eq!(chain.account(&bob.address()).balance, 20);
    assert_eq!(chain.account(&alice.address()).nonce, 1);
    assert!(validate_chain(chain.blocks(), D).is_ok());
}
