// ТРАНСКРИПТ. Оценки уже лежат в блокчейне, поэтому заверять вручную нечего:
// контракт берёт плату и сразу выдаёт документ с QR.

fn info() {
    #{
        title: "Транскрипт",
        group: "Справки и документы",
        icon: "🎓",
        who: "student",
        summary: "Выдаётся сразу после оплаты, проверяется по QR",
        fields: [
            #{ id: "kind", label: "Тип справки", type: "select", required: true, options: [
                #{ id: "all", title: "Транскрипт за весь период обучения" },
                #{ id: "year", title: "Транскрипт за год" },
                #{ id: "semester", title: "Транскрипт за семестр" } ] },
            #{ id: "year", label: "Год", type: "year", when: "year" },
            #{ id: "semester", label: "Семестр", type: "semester", when: "semester" },
            #{ id: "lang", label: "Язык", type: "select", required: true, options: [
                #{ id: "ru", title: "Русский" }, #{ id: "kk", title: "Қазақша" }, #{ id: "en", title: "English" } ] },
        ],
        params: [
            #{ id: "fee", label: "Цена, ₸", value: "200" },
            #{ id: "valid_days", label: "Срок действия, дней", value: "90" },
        ],
    }
}

fn open(args) {
    if !is_student(caller()) { throw "транскрипт может заказать только зарегистрированный студент"; }
    if !(args.lang in ["ru", "kk", "en"]) { throw "выберите язык"; }
    let period = switch args.kind {
        "all" => "весь период",
        "year" => args.year,
        "semester" => args.semester,
        _ => throw "выберите тип транскрипта",
    };
    if period == () || period == "" { throw "укажите год или семестр"; }

    let fee = param_int("fee");
    if fee > 0 {
        hold(fee);
        pay("university", fee);
        log("Оплачено " + tenge(fee));
    }
    this.document = issue("transcript", "Транскрипт: " + period, #{ "Период": period, "Вид": args.kind, "Язык": args.lang }, param_int("valid_days"));
    status("Транскрипт выдан");
    log("Выдан документ " + this.document);
    close();
}

fn actions() { [] }
