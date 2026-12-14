//! Статистика для кабинетов: тенге, посещаемость по предметам, оценки.
//! Считается по подтверждённой цепочке, без очереди.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use axum::Router;
use axum::extract::{Json, State};
use axum::routing::get;
use serde_json::{Value, json};

use super::Node;
use crate::time::date_of;
use crate::transaction::{Mark, SemesterPart, TxPayload};
use crate::transcript::letter;

pub fn admin_routes() -> Router<Arc<Node>> {
    Router::new().route("/api/admin/stats", get(stats))
}

const LETTERS: [&str; 6] = ["A", "B", "C", "D", "FX", "F"];

/// Заявки по контрактам: сколько всего, сколько закрыто и сколько просрочено.
fn case_stats(state: &crate::state::State) -> Vec<Value> {
    state
        .contracts
        .values()
        .map(|c| {
            let cases = || state.cases.values().filter(|x| x.contract == c.id);
            json!({
                "title": c.current().title,
                "total": cases().count(),
                "closed": cases().filter(|x| x.closed).count(),
                "overdue": cases().filter(|x| x.data["overdue"] == true).count(),
            })
        })
        .filter(|v| v["total"] != 0)
        .collect()
}

async fn stats(State(node): State<Arc<Node>>) -> Json<Value> {
    let (blocks, state) = {
        let inner = node.lock();
        (inner.chain.blocks().to_vec(), inner.chain.state().clone())
    };
    let config = &node.config;

    // Тенге студентов: начислено и потрачено по истории счетов, по дням.
    let (mut issued, mut spent) = (0i64, 0i64);
    let mut daily: BTreeMap<String, (i64, i64)> = BTreeMap::new();
    for key in state.students.keys() {
        for h in state.ledger.history.get(key).into_iter().flatten() {
            let day = h.at.map(|a| date_of(a.timestamp));
            if h.amount > 0 {
                issued += h.amount;
            } else {
                spent -= h.amount;
            }
            if let Some(day) = day {
                let d = daily.entry(day).or_default();
                if h.amount > 0 {
                    d.0 += h.amount;
                } else {
                    d.1 -= h.amount;
                }
            }
        }
    }
    let daily: Vec<Value> = daily
        .iter()
        .rev()
        .take(14)
        .rev()
        .map(|(day, (i, s))| json!({ "day": day, "issued": i, "spent": s }))
        .collect();

    // Посещаемость: пары и отметки по предметам — прямо из транзакций.
    let mut lessons: BTreeMap<&str, (u32, u32, u32, BTreeSet<&str>)> = BTreeMap::new();
    for tx in blocks.iter().flat_map(|b| &b.transactions) {
        if let TxPayload::Attendance { subject, entries, .. } = &tx.payload {
            let e = lessons.entry(subject.as_str()).or_default();
            e.0 += 1;
            e.1 += entries.len() as u32;
            e.2 += entries.iter().filter(|x| x.mark == Mark::Manual).count() as u32;
            e.3.extend(entries.iter().map(|x| x.student.as_str()));
        }
    }

    // Оценки: распределение букв по завершённым предметам.
    let subjects: Vec<Value> = config
        .genesis
        .subjects
        .iter()
        .map(|subj| {
            let (count, visits, manual, unique) = lessons.remove(subj.id.as_str()).unwrap_or_default();
            let mut letters: BTreeMap<&str, u32> = LETTERS.map(|c| (c, 0)).into();
            let mut totals = Vec::new();
            for s in state.students.values() {
                let parts: Vec<u32> = SemesterPart::ALL
                    .iter()
                    .filter_map(|p| s.grades.get(&(subj.id.clone(), *p)).copied())
                    .collect();
                if parts.len() == SemesterPart::ALL.len() {
                    let total: u32 = parts.iter().sum();
                    totals.push(total);
                    // A- и B+ считаются вместе с A и B.
                    let group = letter(total).0.trim_end_matches(['+', '-']);
                    *letters.entry(group).or_default() += 1;
                }
            }
            let average = (!totals.is_empty())
                .then(|| f64::from(totals.iter().sum::<u32>()) / totals.len() as f64);
            json!({
                "id": subj.id,
                "name": subj.name,
                "lessons": count,
                "visits": visits,
                "manual": manual,
                "students": unique.len(),
                "avg_per_lesson": (count > 0).then(|| f64::from(visits) / f64::from(count)),
                "completed": totals.len(),
                "average": average,
                "letters": LETTERS.map(|k| json!({ "letter": k, "count": letters[k] })),
            })
        })
        .collect();

    let sold: Vec<Value> = config
        .shop
        .items
        .iter()
        .map(|i| json!({ "name": i.name, "sold": state.sold.get(&i.id).copied().unwrap_or(0), "stock": i.stock }))
        .collect();

    Json(json!({
        "students": state.students.len(),
        "lessons": state.lessons.len(),
        "blocks": blocks.len(),
        "money": {
            "issued": issued,
            "spent": spent,
            "balance": state.students.keys().map(|k| state.balance(k)).sum::<u64>(),
            "shop": state.orders.iter().map(|o| o.price).sum::<u64>(),
            "parking": state.parkings.iter().map(|p| p.price).sum::<u64>(),
        },
        "supply": super::finance::summary(&node, &state),
        "cases": case_stats(&state),
        "daily": daily,
        "subjects": subjects,
        "sold": sold,
        "assignments": state.assignments.len(),
        "submissions": state.submissions.len(),
        "corrections": state.corrections.len(),
    }))
}
