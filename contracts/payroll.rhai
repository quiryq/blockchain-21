// ЗАРПЛАТА. Бухгалтерия готовит ведомость, ректорат подписывает — и контракт
// сам удерживает налоги и раздаёт деньги. Одной подписи недостаточно.
// Ставки упрощённые, менять их можно в параметрах. Имён в блокчейне нет.

fn info() {
    #{
        title: "Зарплатная ведомость",
        group: "Администрация",
        icon: "💼",
        who: "accountant",
        summary: "Бухгалтерия готовит, ректорат подписывает, контракт платит",
        fields: [
            #{ id: "period", label: "Месяц, например 2026-12", type: "text", required: true },
            #{ id: "rows", label: "Начислено сотрудникам", type: "payroll", required: true },
        ],
        params: [
            #{ id: "opv",       label: "Пенсионный взнос (ОПВ), %",               value: "10" },
            #{ id: "opv_max",   label: "ОПВ не больше, ₸",                        value: "425000" },
            #{ id: "vosms",     label: "Медстрахование (ВОСМС), %",               value: "2" },
            #{ id: "ipn",       label: "Подоходный налог (ИПН), %",               value: "10" },
            #{ id: "deduction", label: "Базовый вычет для ИПН (30 МРП), ₸",       value: "129750" },
        ],
    }
}

fn calc(key, gross) {
    let opv = gross * param_int("opv") / 100;
    if opv > param_int("opv_max") { opv = param_int("opv_max"); }
    let vosms = gross * param_int("vosms") / 100;
    let base = gross - opv - vosms - param_int("deduction");
    let ipn = if base > 0 { base * param_int("ipn") / 100 } else { 0 };
    #{ key: key, gross: gross, opv: opv, vosms: vosms, ipn: ipn, net: gross - opv - vosms - ipn }
}

fn open(args) {
    if !caller_is("accountant") { throw "ведомость готовит бухгалтерия"; }
    if args.period == () || args.period.len() != 7 { throw "укажите месяц в виде 2026-12"; }
    let rows = [];
    let seen = #{};
    for line in args.rows.split("\n") {
        if line == "" { continue; }
        let parts = line.split(";");
        let key = parts[0];
        if !is_employee(key) { throw "в ведомости есть незарегистрированный сотрудник"; }
        if seen[key] != () { throw "сотрудник встречается в ведомости дважды"; }
        seen[key] = true;
        let gross = parse_int(parts[1]);
        if gross <= 0 { throw "начисление должно быть больше нуля"; }
        rows.push(calc(key, gross));
    }
    if rows.len() == 0 { throw "ведомость пустая"; }
    this.period = args.period;
    this.rows = rows;
    this.gross = rows.map(|r| r.gross).reduce(|a, b| a + b, 0);
    this.net = rows.map(|r| r.net).reduce(|a, b| a + b, 0);
    this.steps = [#{ role: "accountant", state: "done" }, #{ role: "rector", state: "wait" }];
    status("Ждёт подписи ректората: " + tenge(this.gross) + ", сотрудников " + rows.len());
    log("Бухгалтерия подготовила ведомость за " + this.period);
}

fn do_approve(args) {
    if !caller_is("rector") { throw "ведомость подписывает ректорат"; }
    hold_university(this.gross);
    for r in this.rows { pay(r.key, r.net); }
    let taxes = this.gross - this.net;
    if taxes > 0 { pay("tax", taxes); }
    this.steps[1].state = "done";
    status("Выплачено: " + tenge(this.net) + " на руки, " + tenge(taxes) + " удержано");
    log("Ректорат подписал, контракт выплатил зарплату за " + this.period);
    close();
}

fn do_reject(args) {
    if !caller_is("rector") { throw "ведомость подписывает ректорат"; }
    if args.reason == () || args.reason == "" { throw "укажите причину отказа"; }
    this.steps[1].state = "rejected";
    status("Возвращена: " + args.reason);
    log("Ректорат вернул ведомость: " + args.reason);
    close();
}

fn actions() {
    if !caller_is("rector") { return []; }
    [#{ id: "approve", label: "Подписать и выплатить" },
     #{ id: "reject", label: "Вернуть", danger: true, fields: [#{ id: "reason", label: "Причина", type: "text", required: true }] }]
}
