//! Избирком: ключи слепой подписи и автоматическая выдача бюллетеней.
//!
//! Ключ для каждых выборов свой: публичная часть уходит в блокчейн, секретная
//! остаётся на этом узле. Когда студент просит бюллетень, избирком проверяет
//! право голоса (это делает контракт) и подписывает ослеплённое число,
//! не видя, какой ключ потом проголосует.

use std::sync::Arc;
use std::time::Duration;

use super::Node;
use super::api::{ApiError, internal};
use crate::blind::ElectionKey;
use crate::transaction::TxPayload;

impl Node {
    /// Создаёт ключ для новых выборов и возвращает его публичную часть.
    pub(super) async fn new_election_key(&self) -> Result<String, ApiError> {
        let key = tokio::task::spawn_blocking(ElectionKey::generate)
            .await
            .map_err(|e| internal(e.into()))?
            .map_err(internal)?;
        let n = key.n.clone();
        let mut keys = self.elections();
        keys.push(key);
        self.storage.save_elections(&keys).map_err(internal)?;
        Ok(n)
    }

    /// Подписывает все бюллетени, которые ждут избиркома.
    fn grant_ballots(&self) {
        let Some(me) = self.cabinet_with("election").cloned() else {
            return;
        };
        let keys = self.elections().clone();
        if keys.is_empty() {
            return;
        }
        let state = self.pending_state();
        for case in state.cases.values().filter(|c| c.contract == "election" && !c.closed) {
            let Some(key) = keys.iter().find(|k| case.data["n"] == k.n.as_str()) else {
                continue;
            };
            for (voter, ballot) in case.data["ballots"].as_object().into_iter().flatten() {
                if !ballot["signature"].is_null() {
                    continue;
                }
                let Some(signature) = ballot["blinded"].as_str().and_then(|b| key.sign_blinded(b)) else {
                    continue;
                };
                let granted = self.submit_as(&me, |nonce| TxPayload::CallCase {
                    case: case.id.clone(),
                    action: "grant".into(),
                    args: [("voter".to_owned(), voter.clone()), ("signature".to_owned(), signature)].into(),
                    nonce,
                });
                if let Err(e) = granted {
                    self.log(format!("бюллетень не подписан: {}", e.1));
                }
            }
        }
    }
}

/// Раз в секунду выдаёт бюллетени тем, кто их попросил.
pub async fn ballot_loop(node: Arc<Node>) {
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        let node = node.clone();
        // Подпись RSA — сотни миллисекунд процессора: не в потоке сервера.
        let _ = tokio::task::spawn_blocking(move || node.grant_ballots()).await;
    }
}
