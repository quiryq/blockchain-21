// СПРАВКИ. Простую справку контракт выдаёт сам за секунды: он видит в блокчейне,
// что студент зарегистрирован. Где нужен человек — ждёт подписи отдела.

fn kinds() {
    [
        #{ id: "place",     title: "Справка по месту требования",                              step: "" },
        #{ id: "onay",      title: "Справка для восстановления Онай",                          step: "" },
        #{ id: "voenkomat", title: "Справка для отдела по делам обороны (военкомат)",          step: "military" },
        #{ id: "english80", title: "Справка 80% программы обучения на английском",             step: "dean" },
        #{ id: "form29",    title: "Справка для пособия (многодетным семьям, форма 29)",       step: "dean" },
        #{ id: "form4",     title: "Справка для пособия (по потере кормильца, м.б., форма 4)", step: "dean" },
        #{ id: "form2",     title: "Справка для пособия (по потере кормильца, р.б., форма 2)", step: "dean" },
        #{ id: "kazenergy", title: "Справка для финансирования Казэнерджи",                    step: "dean" },
    ]
}

fn info() {
    #{
        title: "Справка",
        group: "Справки и документы",
        icon: "📄",
        who: "student",
        summary: "Простые справки контракт выдаёт сам, остальные подписывает отдел",
        fields: [
            #{ id: "kind", label: "Тип справки", type: "select", required: true, options: kinds() },
            #{ id: "lang", label: "Язык справки", type: "select", required: true, options: [
                #{ id: "ru", title: "Русский" }, #{ id: "kk", title: "Қазақша" }, #{ id: "en", title: "English" } ] },
            #{ id: "form", label: "Форма справки", type: "select", required: true, options: [
                #{ id: "e", title: "Электронная с QR" }, #{ id: "paper", title: "Бумажная с печатью" } ] },
            #{ id: "region", label: "Область, город", type: "text", when: "voenkomat" },
            #{ id: "note", label: "Комментарий (в блокчейн не попадёт)", type: "textarea", secret: true },
        ],
        params: [
            #{ id: "valid_days",  label: "Срок действия справки, дней", value: "30" },
            #{ id: "review_days", label: "Срок ответа отдела, дней",    value: "3" },
        ],
    }
}

fn open(args) {
    if !is_student(caller()) { throw "справку может заказать только зарегистрированный студент"; }
    let kind = kinds().find(|k| k.id == args.kind);
    if kind == () { throw "выберите тип справки"; }
    if !(args.lang in ["ru", "kk", "en"]) { throw "выберите язык справки"; }
    if !(args.form in ["e", "paper"]) { throw "выберите форму справки"; }
    this.kind = kind.id;
    this.title = kind.title;
    this.fields = #{ "Язык": args.lang, "Форма": if args.form == "e" { "электронная" } else { "бумажная" } };
    if args.region != () && args.region != "" { this.fields["Область, город"] = args.region; }

    if kind.step == "" {
        log("Контракт проверил: студент зарегистрирован. Человек не нужен");
        this.give();
    } else {
        this.steps = [#{ role: kind.step, state: "wait" }];
        status("Ждёт подписи отдела");
        deadline_in(param_int("review_days") * 24 * 60);
    }
}

fn give() {
    this.document = issue("spravka", this.title, this.fields, param_int("valid_days"));
    status("Справка выдана");
    log("Выдан документ " + this.document);
    close();
}

fn do_approve(args) {
    if !caller_is(this.steps[0].role) { throw "эту справку подписывает другой отдел"; }
    this.steps[0].state = "done";
    this.give();
}

fn do_reject(args) {
    if !caller_is(this.steps[0].role) { throw "эту справку подписывает другой отдел"; }
    if args.reason == () || args.reason == "" { throw "укажите причину отказа"; }
    this.steps[0].state = "rejected";
    status("Отказано: " + args.reason);
    log("Отказ: " + args.reason);
    close();
}

// Отдел не ответил вовремя: это видно всем, но заявка не теряется.
fn on_deadline() {
    this.overdue = true;
    status("Отдел просрочил ответ");
    log("Срок ответа истёк — просрочка записана в блокчейн");
}

fn actions() {
    if !caller_is(this.steps[0].role) { return []; }
    [
        #{ id: "approve", label: "Подписать и выдать" },
        #{ id: "reject", label: "Отказать", danger: true, fields: [#{ id: "reason", label: "Причина отказа", type: "text", required: true }] },
    ]
}
