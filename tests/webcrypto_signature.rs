//! Подпись, сделанная в браузере через WebCrypto, проходит проверку
//! `ed25519-dalek` на узле.
//!
//! Вектор получен скриптом `scripts/webcrypto-vector.mjs`: он вызывает тот же
//! API, что и страница студента — `crypto.subtle.generateKey({name: "Ed25519"},
//! false, ...)`, `exportKey("raw", publicKey)` и `crypto.subtle.sign`.
//! Проверить конкретный телефон можно на странице `/selftest` узла.

mod common;

use common::*;
use unicoin::keys::verify_signature;
use unicoin::storage::PrivateFields;
use unicoin::transaction::{AttendanceEntry, Mark, SemesterPart, Transaction, TxPayload};
use unicoin::validation::validate_tx;

const STUDENT: &str = "6c0e78fa9b04a2c6b69d54afc8c9c529f99970d6eed4e4c292063fe08fc6857c";
const LESSON: &str = "l-3f9a1c";
const CODE: &str = "K7M2QX";
const CHECKIN_SIG: &str = "34f7e363174d36eb2cd04e95e90758e4d48cf2d8b44fdbace4fa368c4cb5d528969a1b8a04ddc099fef75f523dd69a3218085cd07195d9fe709daf8dd09f4700";
const PURCHASE_SIG: &str = "0e0d408fc79a595efd6869bbc3efb8b8cab836392d6d1459a3f8f2ee094d0233e11729c21d669160807aeb11e9d3ef314ad1d833e8957e184d531fee0aa51e0b";

#[test]
fn webcrypto_signature_verifies_with_dalek() {
    let message = format!("unicoin|checkin|{LESSON}|{CODE}|{STUDENT}");
    assert!(verify_signature(STUDENT, message.as_bytes(), CHECKIN_SIG));
    // Любое изменение строки ломает подпись.
    let other = format!("unicoin|checkin|{LESSON}|AAAAAA|{STUDENT}");
    assert!(!verify_signature(STUDENT, other.as_bytes(), CHECKIN_SIG));
}

#[test]
fn browser_signed_checkin_and_purchase_pass_validation() {
    let net = Net::new();
    let mut chain = net.chain();
    net.commit(&mut chain, vec![net.teacher_tx(TxPayload::RegisterStudent { student: STUDENT.into() })]);

    // Отметка с телефона внутри Attendance, подписанной преподавателем.
    let attendance = net.attendance(
        LESSON,
        vec![AttendanceEntry {
            student: STUDENT.into(),
            mark: Mark::Signed { code: CODE.into(), signature: CHECKIN_SIG.into() },
        }],
    );
    let grade = net.teacher_tx(TxPayload::Grade {
        student: STUDENT.into(),
        subject: "math".into(),
        part: SemesterPart::Att1,
        points: 20,
    });
    net.commit(&mut chain, vec![attendance, grade]);

    // Покупка кофе, подписанная в браузере.
    let purchase = Transaction {
        payload: TxPayload::Purchase { item: "coffee".into(), price: 20, nonce: 1 },
        signer: STUDENT.into(),
        signature: PURCHASE_SIG.into(),
    };
    assert_eq!(validate_tx(&purchase, chain.state(), &net.config), Ok(()));
    net.commit(&mut chain, vec![purchase]);
    assert_eq!(chain.state().balance(STUDENT), 2);
}

/// Операции, подписанные настоящим `web/crypto.js` (scripts/tx-vector.mjs):
/// строки для подписи в JS и в Rust совпадают, в том числе с кириллицей.
#[test]
fn transactions_signed_by_the_page_verify_on_the_node() {
    #[derive(serde::Deserialize)]
    struct Sealed {
        sealed: PrivateFields,
        hash: String,
    }
    #[derive(serde::Deserialize)]
    struct Vector {
        txs: Vec<Transaction>,
        sealed: Sealed,
    }
    let vector: Vector = serde_json::from_str(include_str!("data/browser_txs.json")).unwrap();
    assert_eq!(vector.txs.len(), 5);
    assert!(vector.txs.iter().all(Transaction::verify));
    assert_eq!(vector.sealed.sealed.hash(), vector.sealed.hash);

    // Подпись покрывает аргументы: подмена значения её ломает.
    let mut forged = vector.txs[2].clone();
    let TxPayload::OpenCase { args, .. } = &mut forged.payload else { panic!("ожидали заявку") };
    args.insert("lang".into(), "en".into());
    assert!(!forged.verify());
}
