// ЗАЯВКИ ПО МАРШРУТУ: академическая мобильность и тема диплома. Маршрут — просто
// список ролей: чтобы поменять порядок подписей, меняют одну строку.

fn kinds() {
    [
        #{ id: "mobility", title: "Заявка на академическую мобильность", route: ["dean", "rector"] },
        #{ id: "diploma", title: "Заявка на согласование темы диплома", route: ["teacher", "dean"] },
    ]
}

fn info() {
    #{
        title: "Мобильность и диплом",
        group: "Заявки",
        icon: "🌍",
        who: "student",
        summary: "Подписи собираются по маршруту, контракт следит за порядком",
        fields: [
            #{ id: "kind", label: "Тип заявки", type: "select", required: true, options: kinds() },
            #{ id: "topic", label: "Тема диплома или вуз и страна", type: "text", required: true },
            #{ id: "note", label: "Обоснование (в блокчейн не попадёт)", type: "textarea", secret: true },
        ],
        params: [#{ id: "review_days", label: "Срок каждой подписи, дней", value: "5" }],
    }
}

fn open(args) {
    if !is_student(caller()) { throw "заявку может подать только зарегистрированный студент"; }
    let kind = kinds().find(|k| k.id == args.kind);
    if kind == () { throw "выберите тип заявки"; }
    if args.topic == () || args.topic.len() < 5 { throw "заполните тему или вуз"; }
    this.title = kind.title;
    this.topic = args.topic;
    this.steps = kind.route.map(|r| #{ role: r, state: "wait" });
    status("Ждёт подписи 1 из " + this.steps.len());
    deadline_in(param_int("review_days") * 24 * 60);
}

fn current() {
    for (step, i) in this.steps { if step.state == "wait" { return i; } }
    -1
}

fn do_approve(args) {
    let i = this.current();
    if !caller_is(this.steps[i].role) { throw "сейчас ждём не вас"; }
    this.steps[i].state = "done";
    log("Согласовано");
    if i + 1 < this.steps.len() {
        status("Ждёт подписи " + (i + 2) + " из " + this.steps.len());
        deadline_in(param_int("review_days") * 24 * 60);
    } else {
        this.document = issue("zayavka", this.title, #{ "Тема": this.topic }, 0);
        status("Согласовано всеми");
        close();
    }
}

fn do_reject(args) {
    let i = this.current();
    if !caller_is(this.steps[i].role) { throw "сейчас ждём не вас"; }
    if args.reason == () || args.reason == "" { throw "укажите причину отказа"; }
    this.steps[i].state = "rejected";
    status("Отказано: " + args.reason);
    log("Отказ: " + args.reason);
    close();
}

fn on_deadline() {
    this.overdue = true;
    log("Срок подписи истёк — просрочка записана в блокчейн");
}

fn actions() {
    let i = this.current();
    if i < 0 || !caller_is(this.steps[i].role) { return []; }
    [#{ id: "approve", label: "Согласовать" },
     #{ id: "reject", label: "Отказать", danger: true, fields: [#{ id: "reason", label: "Причина отказа", type: "text", required: true }] }]
}
