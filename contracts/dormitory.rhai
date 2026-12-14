// ОБЩЕЖИТИЕ. Залог студента лежит под холдом в контракте: ни студент, ни
// университет не могут его забрать в обход правил. Никто не ответил в срок —
// залог возвращается сам.

fn info() {
    #{
        title: "Заявка на общежитие",
        group: "Заявки",
        icon: "🏠",
        who: "student",
        summary: "Офис регистратора → комендант. Залог хранит контракт",
        fields: [
            #{ id: "room", label: "Какая комната нужна", type: "select", required: true, options: [
                #{ id: "2", title: "На двоих" }, #{ id: "3", title: "На троих" }, #{ id: "any", title: "Любая" } ] },
            #{ id: "city", label: "Откуда вы приехали (в блокчейн не попадёт)", type: "text", required: true, secret: true },
            #{ id: "note", label: "Льготы, пожелания (в блокчейн не попадёт)", type: "textarea", secret: true },
        ],
        params: [
            #{ id: "places", label: "Всего мест", value: "20" },
            #{ id: "deposit", label: "Залог, ₸", value: "2000" },
            #{ id: "review_minutes", label: "Срок ответа, минут", value: "4320" },
            #{ id: "stay_days", label: "Срок проживания, дней", value: "150" },
        ],
    }
}

fn open(args) {
    if !is_student(caller()) { throw "заявку может подать только зарегистрированный студент"; }
    if !(args.room in ["2", "3", "any"]) { throw "выберите комнату"; }
    let residents = memory("residents");
    if residents == () { residents = #{}; }
    if residents[caller()] != () { throw "у вас уже есть заявка или место в общежитии"; }
    if residents.len() >= param_int("places") { throw "свободных мест нет"; }

    hold(param_int("deposit"));
    residents[caller()] = case_id();
    remember("residents", residents);

    this.room = args.room;
    this.steps = [#{ role: "dean", state: "wait" }, #{ role: "dorm", state: "wait" }];
    status("Ждёт офис регистратора");
    log("Место забронировано, залог " + tenge(held()) + " под холдом");
    deadline_in(param_int("review_minutes"));
}

fn free_place() {
    let residents = memory("residents");
    residents.remove(applicant());
    remember("residents", residents);
}

fn do_approve(args) {
    if !caller_is("dean") || this.steps[0].state != "wait" { throw "сейчас ждём не вас"; }
    this.steps[0].state = "done";
    status("Одобрено, ждёт коменданта");
    log("Офис регистратора одобрил");
    deadline_in(param_int("review_minutes"));
}

fn do_settle(args) {
    if !caller_is("dorm") || this.steps[0].state != "done" || this.steps[1].state != "wait" { throw "сейчас ждём не вас"; }
    if args.number == () || args.number == "" { throw "укажите номер комнаты"; }
    this.steps[1].state = "done";
    this.number = args.number;
    status("Заселён, комната " + args.number);
    log("Комендант заселил в комнату " + args.number);
    deadline_in(param_int("stay_days") * 24 * 60);
}

fn do_reject(args) {
    let waiting = if this.steps[0].state == "wait" { 0 } else { 1 };
    if this.number != () || !caller_is(this.steps[waiting].role) { throw "сейчас ждём не вас"; }
    if args.reason == () || args.reason == "" { throw "укажите причину отказа"; }
    this.steps[waiting].state = "rejected";
    free_place();
    refund();
    status("Отказано: " + args.reason);
    log("Отказ, залог возвращён: " + args.reason);
    close();
}

// Выселение: комендант удерживает ущерб, остальное контракт возвращает.
fn do_checkout(args) {
    if !caller_is("dorm") || this.number == () { throw "выселяет комендант после заселения"; }
    let damage = if args.damage == () || args.damage == "" { 0 } else { parse_int(args.damage) };
    if damage < 0 || damage > held() { throw "ущерб — от 0 до " + tenge(held()); }
    if damage > 0 { pay("university", damage); }
    free_place();
    let back = refund();
    status("Выселен, возвращено " + tenge(back));
    log("Выселение: удержано " + tenge(damage) + ", возвращено " + tenge(back));
    close();
}

fn on_deadline() {
    if this.number != () {
        status("Срок проживания закончился, комната " + this.number);
        log("Срок проживания закончился — коменданту нужно оформить выселение");
        return;
    }
    free_place();
    refund();
    status("Не рассмотрели вовремя, залог возвращён");
    log("Ответа в срок не было: контракт сам вернул залог");
    close();
}

fn actions() {
    let reject = #{ id: "reject", label: "Отказать", danger: true, fields: [#{ id: "reason", label: "Причина отказа", type: "text", required: true }] };
    if caller_is("dean") && this.steps[0].state == "wait" { return [#{ id: "approve", label: "Одобрить" }, reject]; }
    if !caller_is("dorm") || this.steps[0].state != "done" { return []; }
    if this.number == () {
        return [#{ id: "settle", label: "Заселить", fields: [#{ id: "number", label: "Номер комнаты", type: "text", required: true }] }, reject];
    }
    [#{ id: "checkout", label: "Выселить", fields: [#{ id: "damage", label: "Удержать за ущерб, ₸", type: "number" }] }]
}
