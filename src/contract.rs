//! Смарт-контракты: код на Rhai хранится в цепочке, и каждый узел выполняет
//! его сам.
//!
//! Контракт описывает правила (`spravka.rhai`, `dormitory.rhai`…), а **дело** —
//! одна заявка, ведомость или выборы по этим правилам. Функции контракта:
//!
//! | Функция | Когда вызывается |
//! | --- | --- |
//! | `info()` | описание формы: название, поля |
//! | `open(args)` | новое дело |
//! | `do_<действие>(args)` | шаг в деле |
//! | `on_deadline()` | наступил срок |
//! | `actions()` | какие кнопки показать тому, кто смотрит |
//!
//! Данные дела лежат в `this`. Деньги, документы и оценки контракт меняет
//! только через функции узла, и каждая сама проверяет права.
//!
//! Выполнение атомарно: контракт работает с копией состояния, и при любой
//! ошибке не меняется ничего. Чтобы результат совпадал у всех узлов:
//! - нет дробных чисел, случайности и часов — время берётся из блока;
//! - все лимиты заданы явно: в Rhai по умолчанию они разные в отладочной
//!   и обычной сборке;
//! - версия Rhai закреплена в `Cargo.toml`: это часть правил сети.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use rhai::serde::{from_dynamic, to_dynamic};
use rhai::{AST, CallFnOptions, Dynamic, Engine, EvalAltResult, Map, Scope};
use serde_json::{Value, json};

use crate::blind;
use crate::config::ChainConfig;
use crate::keys::is_valid_public_key;
use crate::money::{Purse, UNIVERSITY, institution, tenge};
use crate::state::{Location, State};
use crate::transaction::{Args, SemesterPart, is_hex_hash, text_hash};

/// Сколько операций может выполнить один вызов: бесконечный цикл оборвётся.
const MAX_OPERATIONS: u64 = 300_000;
pub const MAX_CODE: usize = 32 * 1024;
/// Аргументы одного вызова, байт.
pub const MAX_ARGS: usize = 32 * 1024;

#[derive(Debug, Clone)]
pub struct Contract {
    pub id: String,
    /// Касса контракта: деньги, которыми он распоряжается по своим правилам.
    pub pool: Purse,
    /// Общая память всех дел (например, занятые места в общежитии).
    pub shared: Value,
    /// Версии кода. Дело до конца живёт по той версии, по которой открыто.
    pub versions: Vec<ContractVersion>,
}

#[derive(Debug, Clone)]
pub struct ContractVersion {
    pub title: String,
    pub code: String,
    pub params: Args,
    pub author: String,
    pub at: Option<Location>,
}

impl Contract {
    pub fn current(&self) -> &ContractVersion {
        self.versions.last().expect("у контракта есть хотя бы одна версия")
    }
}

#[derive(Debug, Clone)]
pub struct Case {
    pub id: String,
    /// Порядковый номер в сети: новые дела показываем сверху.
    pub number: usize,
    pub contract: String,
    pub version: usize,
    pub applicant: String,
    /// `this` контракта.
    pub data: Value,
    /// Захолдированные деньги и чьи они.
    pub held: Purse,
    pub payer: String,
    pub status: String,
    pub deadline: Option<u64>,
    pub closed: bool,
    pub log: Vec<CaseEvent>,
    pub at: Option<Location>,
}

#[derive(Debug, Clone)]
pub struct CaseEvent {
    pub text: String,
    /// Ключ того, кто действовал; пусто — контракт сам, по сроку.
    pub by: String,
    pub at: Option<Location>,
}

/// Документ, выданный контрактом: справка, транскрипт, обходной лист.
#[derive(Debug, Clone)]
pub struct Document {
    pub number: String,
    pub kind: String,
    pub title: String,
    pub student: String,
    pub fields: BTreeMap<String, String>,
    pub case: String,
    pub valid_until: Option<u64>,
    pub at: Option<Location>,
}

/// Контракты, которые разворачивает ректорат при запуске сети: `(id, код)`.
pub const LIBRARY: [(&str, &str); 12] = [
    ("spravka", include_str!("../contracts/spravka.rhai")),
    ("transcript", include_str!("../contracts/transcript.rhai")),
    ("dormitory", include_str!("../contracts/dormitory.rhai")),
    ("fx", include_str!("../contracts/fx.rhai")),
    ("appeal", include_str!("../contracts/appeal.rhai")),
    ("obhodnoy", include_str!("../contracts/obhodnoy.rhai")),
    ("zayavka", include_str!("../contracts/zayavka.rhai")),
    ("anketa", include_str!("../contracts/anketa.rhai")),
    ("scholarship", include_str!("../contracts/scholarship.rhai")),
    ("payroll", include_str!("../contracts/payroll.rhai")),
    ("memorandum", include_str!("../contracts/memorandum.rhai")),
    ("election", include_str!("../contracts/election.rhai")),
];

type Res<T> = Result<T, Box<EvalAltResult>>;

/// Рабочая копия всего, что может изменить контракт.
struct Exec {
    state: State,
    config: ChainConfig,
    contract: Contract,
    case: Case,
    caller: String,
    at: Option<Location>,
}

fn money(amount: i64) -> Res<u64> {
    match u64::try_from(amount) {
        Ok(a) if a > 0 => Ok(a),
        _ => Err("сумма должна быть больше нуля".into()),
    }
}

impl Exec {
    fn title(&self) -> String {
        self.contract.versions[self.case.version].title.clone()
    }

    fn is_person(&self, key: &str) -> bool {
        self.state.is_registered(key) || self.state.employees.contains(key)
    }

    fn note(&mut self, account: &str, amount: i64, text: &str) {
        let text = format!("{}: {text}", self.title());
        self.state.ledger.note(account, amount, text, false, self.at);
    }

    /// Забирает деньги со счёта под холд дела.
    fn hold_from(&mut self, account: &str, amount: i64) -> Res<()> {
        let amount = money(amount)?;
        if self.case.held.total() > 0 && self.case.payer != account {
            return Err("в деле уже лежат деньги другого плательщика".into());
        }
        let taken = self
            .state
            .ledger
            .withdraw(account, amount, true)
            .map_err(|e| e.to_string())?;
        self.case.held.add(taken);
        self.case.payer = account.to_owned();
        self.note(account, -(amount as i64), "деньги переданы контракту");
        Ok(())
    }

    fn check_recipient(&self, to: &str) -> Res<()> {
        if institution(to).is_some() || self.is_person(to) {
            Ok(())
        } else {
            Err("получатель не зарегистрирован".into())
        }
    }

    fn pay(&mut self, to: &str, amount: i64) -> Res<()> {
        let amount = money(amount)?;
        self.check_recipient(to)?;
        if self.case.held.take(amount, true).is_none() {
            return Err(format!("под холдом {}, а нужно {}", tenge(self.case.held.total()), tenge(amount)).into());
        }
        self.state.ledger.credit(to, Purse::free(amount));
        self.note(to, amount as i64, "выплата по контракту");
        Ok(())
    }

    fn pool_pay(&mut self, to: &str, amount: i64) -> Res<()> {
        let amount = money(amount)?;
        self.check_recipient(to)?;
        if self.contract.pool.take(amount, true).is_none() {
            return Err(format!("в кассе контракта {}, а нужно {}", tenge(self.contract.pool.total()), tenge(amount)).into());
        }
        self.state.ledger.credit(to, Purse::free(amount));
        self.note(to, amount as i64, "выплата из кассы контракта");
        Ok(())
    }

    fn refund(&mut self) -> i64 {
        let money = std::mem::take(&mut self.case.held);
        let total = money.total() as i64;
        if total > 0 {
            let payer = self.case.payer.clone();
            self.state.ledger.credit(&payer, money);
            self.note(&payer, total, "возврат");
        }
        total
    }

    fn issue(&mut self, kind: &str, title: &str, fields: Map, valid_days: i64) -> Res<String> {
        let number = format!("UC-{:06}", self.state.documents.len() + 1);
        let fields = fields
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let valid_until = (valid_days > 0).then(|| self.state.now + valid_days as u64 * 86_400);
        let case = self.case.id.clone();
        self.state.documents.insert(
            number.clone(),
            Document {
                number: number.clone(),
                kind: kind.to_owned(),
                title: title.to_owned(),
                student: self.case.applicant.clone(),
                fields,
                case,
                valid_until,
                at: self.at,
            },
        );
        Ok(number)
    }

    /// Итог по предмету: сумма трёх частей или -1, если оценки ещё не все.
    fn total(&self, student: &str, subject: &str) -> i64 {
        let Some(s) = self.state.student(student) else {
            return -1;
        };
        let mut sum = 0;
        for part in SemesterPart::ALL {
            match s.grades.get(&(subject.to_owned(), part)) {
                Some(p) => sum += i64::from(*p),
                None => return -1,
            }
        }
        sum
    }

    fn set_points(&mut self, student: &str, subject: &str, part: &str, points: i64, pay: bool) -> Res<()> {
        let allowed = self.config.is_dean(&self.caller) || self.config.teaches(&self.caller, subject);
        if !allowed {
            return Err("менять оценки могут преподаватель предмета и офис регистратора".into());
        }
        let part = parse_part(part)?;
        let points = u32::try_from(points)
            .ok()
            .filter(|p| *p <= part.max_points())
            .ok_or_else(|| format!("за «{}» можно поставить от 0 до {}", part.label(), part.max_points()))?;
        let key = (subject.to_owned(), part);
        let Some(old) = self.state.student(student).and_then(|s| s.grades.get(&key).copied()) else {
            return Err("этой оценки ещё нет".into());
        };
        let reason = self.title();
        let rate = if pay { self.config.genesis.tenge_per_point } else { 0 };
        self.state.change_grade(student, subject, part, old, points, rate, &reason, &self.config, self.at);
        Ok(())
    }
}

fn parse_part(part: &str) -> Res<SemesterPart> {
    SemesterPart::ALL
        .into_iter()
        .find(|p| p.as_str() == part)
        .ok_or_else(|| "часть семестра — Att1, Att2 или Final".into())
}

/// Движок с функциями узла. Всё, чего здесь нет, контракту недоступно.
fn engine(ctx: &Rc<RefCell<Exec>>) -> Engine {
    let mut e = base_engine();

    /// Регистрирует функцию с доступом к рабочей копии.
    macro_rules! host {
        ($name:literal, |$x:ident $(, $arg:ident : $ty:ty)*| -> $ret:ty $body:block) => {{
            let ctx = ctx.clone();
            e.register_fn($name, move |$($arg: $ty),*| -> $ret {
                #[allow(unused_mut)]
                let mut $x = ctx.borrow_mut();
                $body
            });
        }};
        ($name:literal, |$x:ident $(, $arg:ident : $ty:ty)*| $body:expr) => {{
            let ctx = ctx.clone();
            e.register_fn($name, move |$($arg: $ty),*| {
                #[allow(unused_mut)]
                let mut $x = ctx.borrow_mut();
                $body
            });
        }};
    }

    // Кто и когда
    host!("caller", |x| x.caller.clone());
    host!("applicant", |x| x.case.applicant.clone());
    host!("case_id", |x| x.case.id.clone());
    host!("now", |x| x.state.now as i64);
    host!("caller_is", |x, role: &str| x.config.has_role(&x.caller, role));
    host!("is_student", |x, key: &str| x.state.is_registered(key));
    host!("students_count", |x| x.state.students.len() as i64);
    host!("is_employee", |x, key: &str| x.state.employees.contains(key));
    host!("param", |x, name: &str| x.contract.versions[x.case.version]
        .params
        .get(name)
        .cloned()
        .unwrap_or_default());
    host!("param_int", |x, name: &str| -> Res<i64> {
        x.contract.versions[x.case.version]
            .params
            .get(name)
            .and_then(|v| v.trim().parse().ok())
            .ok_or_else(|| format!("у контракта нет числового параметра «{name}»").into())
    });

    // Ход дела
    host!("status", |x, text: &str| x.case.status = text.to_owned());
    host!("log", |x, text: &str| {
        let event = CaseEvent { text: text.to_owned(), by: x.caller.clone(), at: x.at };
        x.case.log.push(event);
    });
    host!("close", |x| -> Res<()> {
        if x.case.held.total() > 0 {
            return Err("нельзя закрыть дело, пока в нём лежат деньги".into());
        }
        x.case.closed = true;
        x.case.deadline = None;
        Ok(())
    });
    host!("deadline_in", |x, minutes: i64| -> Res<()> {
        if !(1..=10 * 525_600).contains(&minutes) {
            return Err("срок — от 1 минуты до 10 лет".into());
        }
        x.case.deadline = Some(x.state.now + minutes as u64 * 60);
        Ok(())
    });
    host!("deadline_at", |x, time: i64| -> Res<()> {
        let time = u64::try_from(time).unwrap_or(0);
        if time <= x.state.now {
            return Err("срок уже прошёл".into());
        }
        x.case.deadline = Some(time);
        Ok(())
    });
    host!("clear_deadline", |x| x.case.deadline = None);

    // Деньги
    host!("tenge", |_x, amount: i64| tenge(amount.max(0) as u64));
    host!("hold", |x, amount: i64| -> Res<()> {
        let caller = x.caller.clone();
        x.hold_from(&caller, amount)
    });
    host!("hold_university", |x, amount: i64| -> Res<()> {
        if !x.config.has_role(&x.caller, "rector") {
            return Err("деньгами университета распоряжается ректорат".into());
        }
        x.hold_from(UNIVERSITY, amount)
    });
    host!("held", |x| x.case.held.total() as i64);
    host!("pay", |x, to: &str, amount: i64| -> Res<()> { x.pay(to, amount) });
    host!("refund", |x| x.refund());
    host!("pool", |x| x.contract.pool.total() as i64);
    host!("pool_pay", |x, to: &str, amount: i64| -> Res<()> { x.pool_pay(to, amount) });
    host!("held_by", |x, key: &str| x
        .state
        .cases
        .values()
        .filter(|c| c.payer == key)
        .map(|c| c.held.total() as i64)
        .sum::<i64>());

    // Учёба
    host!("subjects", |x| x
        .config
        .genesis
        .subjects
        .iter()
        .map(|s| Dynamic::from(s.id.clone()))
        .collect::<rhai::Array>());
    host!("subject_name", |x, id: &str| x.config.subject_name(id).to_owned());
    host!("is_subject", |x, id: &str| x.config.subject(id).is_some());
    host!("credits", |x, id: &str| x.config.subject(id).map_or(0, |s| i64::from(s.credits)));
    host!("teaches", |x, id: &str| x.config.teaches(&x.caller, id));
    host!("total", |x, key: &str, subject: &str| x.total(key, subject));
    host!("points", |x, key: &str, subject: &str, part: &str| -> Res<i64> {
        let part = parse_part(part)?;
        Ok(x.state
            .student(key)
            .and_then(|s| s.grades.get(&(subject.to_owned(), part)))
            .map_or(-1, |p| i64::from(*p)))
    });
    host!("max_points", |_x, part: &str| -> Res<i64> { Ok(i64::from(parse_part(part)?.max_points())) });
    host!("set_points", |x, key: &str, subject: &str, part: &str, points: i64, pay: bool| -> Res<()> {
        x.set_points(key, subject, part, points, pay)
    });

    // Документы
    host!("issue", |x, kind: &str, title: &str, fields: Map, valid_days: i64| -> Res<String> {
        x.issue(kind, title, fields, valid_days)
    });

    // Общая память контракта
    host!("memory", |x, name: &str| -> Res<Dynamic> {
        to_dynamic(x.contract.shared.get(name).cloned().unwrap_or(Value::Null))
    });
    host!("remember", |x, name: &str, value: Dynamic| -> Res<()> {
        let value: Value = from_dynamic(&value)?;
        x.contract.shared[name] = value;
        Ok(())
    });

    // Криптография
    host!("is_hash", |_x, s: &str| is_hex_hash(s));
    host!("sha256", |_x, s: &str| text_hash(s));
    host!("is_election_key", |_x, n: &str| blind::valid_modulus(n));
    host!("blind_signature_ok", |_x, n: &str, blinded: &str, sig: &str| blind::blind_signature_ok(n, blinded, sig));
    host!("credential_ok", |x, n: &str, credential: &str| blind::credential_ok(n, &x.case.id, &x.caller, credential));
    e
}

fn base_engine() -> Engine {
    let mut e = Engine::new();
    e.set_max_operations(MAX_OPERATIONS)
        .set_max_call_levels(16)
        .set_max_expr_depths(64, 64)
        .set_max_string_size(MAX_CODE)
        .set_max_array_size(5_000)
        .set_max_map_size(5_000)
        .set_max_functions(64)
        .set_max_variables(128);
    e.disable_symbol("eval").disable_symbol("print").disable_symbol("debug");
    e
}

/// Сообщение для человека: `throw "…"` из контракта — как есть, остальное —
/// с пометкой, что ошибка в самом коде.
#[allow(clippy::boxed_local)] // Rhai отдаёт ошибки именно так
fn describe(e: Box<EvalAltResult>) -> String {
    match e.unwrap_inner() {
        EvalAltResult::ErrorRuntime(m, _) => m.to_string(),
        EvalAltResult::ErrorTooManyOperations(_) => "контракт превысил лимит операций".into(),
        other => format!("ошибка в коде контракта: {other}"),
    }
}

fn compile(code: &str) -> Result<AST, String> {
    base_engine().compile(code).map_err(|e| format!("код не компилируется: {e}"))
}

fn has_fn(ast: &AST, name: &str, params: usize) -> bool {
    ast.iter_functions().any(|f| f.name == name && f.params.len() == params)
}

impl Exec {
    /// Выполняет функцию контракта. Возвращает изменённую рабочую копию.
    fn run(mut self, function: &str, args: Option<&Args>) -> Result<(Exec, Dynamic), String> {
        let ast = compile(&self.contract.versions[self.case.version].code)?;
        let params = usize::from(args.is_some());
        if !has_fn(&ast, function, params) {
            return Err(format!("в контракте нет действия «{}»", function.trim_start_matches("do_")));
        }
        let mut this = to_dynamic(std::mem::take(&mut self.case.data)).map_err(describe)?;
        let ctx = Rc::new(RefCell::new(self));
        let e = engine(&ctx);
        let options = CallFnOptions::new().eval_ast(false).bind_this_ptr(&mut this);
        let mut scope = Scope::new();
        let result = match args {
            Some(a) => {
                let a = to_dynamic(a).map_err(describe)?;
                e.call_fn_with_options::<Dynamic>(options, &mut scope, &ast, function, (a,))
            }
            None => e.call_fn_with_options::<Dynamic>(options, &mut scope, &ast, function, ()),
        }
        .map_err(describe)?;
        drop(e);
        let mut exec = Rc::try_unwrap(ctx)
            .map_err(|_| "внутренняя ошибка движка".to_owned())?
            .into_inner();
        exec.case.data = from_dynamic(&this).map_err(describe)?;
        Ok((exec, result))
    }
}

/// Описание контракта из `info()`: название и поля формы.
fn read_info(code: &str) -> Result<Value, String> {
    let ast = compile(code)?;
    for (name, params) in [("info", 0), ("open", 1), ("actions", 0)] {
        if !has_fn(&ast, name, params) {
            return Err(format!("в контракте нет обязательной функции {name}"));
        }
    }
    let options = CallFnOptions::new().eval_ast(false);
    let info = base_engine()
        .call_fn_with_options::<Dynamic>(options, &mut Scope::new(), &ast, "info", ())
        .map_err(describe)?;
    let info: Value = from_dynamic(&info).map_err(describe)?;
    if info["title"].as_str().is_none_or(|t| t.trim().is_empty() || t.chars().count() > 80) {
        return Err("info() должна вернуть title до 80 символов".into());
    }
    Ok(info)
}

impl State {
    fn exec(&self, config: &ChainConfig, contract: Contract, case: Case, caller: &str, at: Option<Location>) -> Exec {
        Exec {
            state: self.clone(),
            config: config.clone(),
            contract,
            case,
            caller: caller.to_owned(),
            at,
        }
    }

    /// Принимает результат выполнения: контракт, дело и всё состояние.
    fn commit(&mut self, exec: Exec) {
        *self = exec.state;
        self.contracts.insert(exec.contract.id.clone(), exec.contract);
        self.cases.insert(exec.case.id.clone(), exec.case);
    }

    pub fn deploy_contract(
        &mut self,
        id: &str,
        code: &str,
        params: &Args,
        author: &str,
        at: Option<Location>,
    ) -> Result<(), String> {
        let info = read_info(code)?;
        // Чего нет в транзакции, берётся из самого кода контракта.
        let mut params = params.clone();
        for p in info["params"].as_array().into_iter().flatten() {
            if let (Some(id), Some(value)) = (p["id"].as_str(), p["value"].as_str()) {
                params.entry(id.to_owned()).or_insert_with(|| value.to_owned());
            }
        }
        let version = ContractVersion {
            title: info["title"].as_str().unwrap_or(id).to_owned(),
            code: code.to_owned(),
            params,
            author: author.to_owned(),
            at,
        };
        self.contracts
            .entry(id.to_owned())
            .or_insert_with(|| Contract {
                id: id.to_owned(),
                pool: Purse::default(),
                shared: json!({}),
                versions: Vec::new(),
            })
            .versions
            .push(version);
        Ok(())
    }

    pub fn open_case(
        &mut self,
        config: &ChainConfig,
        contract: &str,
        args: &Args,
        caller: &str,
        id: &str,
        at: Option<Location>,
    ) -> Result<(), String> {
        let contract = self.contracts.get(contract).cloned().ok_or("такого контракта нет")?;
        let case = Case {
            id: id.to_owned(),
            number: self.cases.len(),
            contract: contract.id.clone(),
            version: contract.versions.len() - 1,
            applicant: caller.to_owned(),
            data: json!({}),
            held: Purse::default(),
            payer: String::new(),
            status: "Открыто".into(),
            deadline: None,
            closed: false,
            log: Vec::new(),
            at,
        };
        let (exec, _) = self.exec(config, contract, case, caller, at).run("open", Some(args))?;
        self.commit(exec);
        Ok(())
    }

    pub fn call_case(
        &mut self,
        config: &ChainConfig,
        id: &str,
        action: &str,
        args: &Args,
        caller: &str,
        at: Option<Location>,
    ) -> Result<(), String> {
        let case = self.cases.get(id).cloned().ok_or("такого дела нет")?;
        if case.closed {
            return Err("дело уже закрыто".into());
        }
        let contract = self.contracts[&case.contract].clone();
        let (exec, _) = self
            .exec(config, contract, case, caller, at)
            .run(&format!("do_{action}"), Some(args))?;
        self.commit(exec);
        Ok(())
    }

    /// Наступил срок. Ошибка в контракте не должна повторяться вечно:
    /// тогда срок просто снимается, а в деле остаётся запись.
    pub fn run_deadline(&mut self, config: &ChainConfig, id: &str, at: Option<Location>) {
        let Some(case) = self.cases.get_mut(id) else {
            return;
        };
        case.deadline = None;
        let case = case.clone();
        let contract = self.contracts[&case.contract].clone();
        match self.exec(config, contract, case, "", at).run("on_deadline", None) {
            Ok((exec, _)) => self.commit(exec),
            Err(e) => {
                if let Some(case) = self.cases.get_mut(id) {
                    case.log.push(CaseEvent {
                        text: format!("Срок наступил, но контракт не сработал: {e}"),
                        by: String::new(),
                        at,
                    });
                }
            }
        }
    }

    /// Дела, у которых срок уже наступил: `(дело, срок)`.
    pub fn due_cases(&self, now: u64) -> Vec<(String, u64)> {
        self.cases
            .values()
            .filter(|c| !c.closed)
            .filter_map(|c| c.deadline.filter(|d| *d <= now).map(|d| (c.id.clone(), d)))
            .collect()
    }

    /// Описание формы контракта (текущая версия).
    pub fn contract_info(&self, id: &str) -> Option<Value> {
        read_info(&self.contracts.get(id)?.current().code).ok()
    }

    /// Какие действия доступны в деле тому, кто смотрит. Только чтение:
    /// рабочая копия после вызова выбрасывается.
    pub fn case_actions(&self, config: &ChainConfig, id: &str, viewer: &str) -> Vec<Value> {
        let Some(case) = self.cases.get(id).filter(|c| !c.closed).cloned() else {
            return Vec::new();
        };
        let contract = self.contracts[&case.contract].clone();
        self.exec(config, contract, case, viewer, None)
            .run("actions", None)
            .ok()
            .and_then(|(_, r)| from_dynamic::<Value>(&r).ok())
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default()
    }

    /// Деньги под холдом и в кассах контрактов.
    pub fn locked_money(&self) -> u64 {
        self.cases.values().map(|c| c.held.total()).sum::<u64>()
            + self.contracts.values().map(|c| c.pool.total()).sum::<u64>()
    }

    /// Переносит дела и документы на новый ключ студента: новый телефон
    /// не даёт ни второго голоса, ни второй стипендии.
    pub(crate) fn migrate_cases(&mut self, old: &str, new: &str) {
        for c in self.cases.values_mut() {
            if c.applicant == old {
                c.applicant = new.to_owned();
            }
            if c.payer == old {
                c.payer = new.to_owned();
            }
            replace_key(&mut c.data, old, new);
        }
        for c in self.contracts.values_mut() {
            replace_key(&mut c.shared, old, new);
        }
        for d in self.documents.values_mut().filter(|d| d.student == old) {
            d.student = new.to_owned();
        }
    }
}

fn replace_key(value: &mut Value, old: &str, new: &str) {
    match value {
        Value::String(s) if s == old => *s = new.to_owned(),
        Value::Array(a) => a.iter_mut().for_each(|v| replace_key(v, old, new)),
        Value::Object(m) => {
            if let Some(v) = m.remove(old) {
                m.insert(new.to_owned(), v);
            }
            m.values_mut().for_each(|v| replace_key(v, old, new));
        }
        _ => {}
    }
}

/// Имена аргументов и их общий размер в порядке.
pub fn valid_args(args: &Args) -> bool {
    args.keys().all(|k| crate::config::is_valid_id(k))
        && args.iter().map(|(k, v)| k.len() + v.len()).sum::<usize>() <= MAX_ARGS
}

/// Вызывать контракт может любой корректный ключ: права проверяет сам
/// контракт. Так голосует одноразовый ключ и подписывает партнёр.
pub fn valid_caller(key: &str) -> bool {
    is_valid_public_key(key)
}
