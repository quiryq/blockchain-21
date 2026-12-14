// АПЕЛЛЯЦИЯ. Преподаватель отвечает, офис регистратора утверждает.
// Оценку меняет сам контракт и только с обеими подписями.

fn info() {
    #{
        title: "Заявление на апелляцию",
        group: "Заявки",
        icon: "⚖️",
        who: "student",
        summary: "Преподаватель → офис регистратора. Оценку меняет контракт",
        fields: [
            #{ id: "subject", label: "Предмет", type: "subject", required: true },
            #{ id: "part", label: "За что оценка", type: "part", required: true },
            #{ id: "reason", label: "Почему не согласны (в блокчейн не попадёт)", type: "textarea", required: true, secret: true },
        ],
        params: [#{ id: "review_days", label: "Срок ответа, дней", value: "5" }],
    }
}

fn open(args) {
    if !is_student(caller()) { throw "апелляцию может подать только зарегистрированный студент"; }
    if args.subject == () || !is_subject(args.subject) { throw "выберите предмет"; }
    if args.part == () { throw "выберите, за что оценка"; }
    let now_points = points(caller(), args.subject, args.part);
    if now_points < 0 { throw "этой оценки ещё нет"; }
    this.subject = args.subject;
    this.part = args.part;
    this.old = now_points;
    this.steps = [#{ role: "teacher", state: "wait" }, #{ role: "dean", state: "wait" }];
    status("Ждёт преподавателя: " + subject_name(args.subject) + ", сейчас " + now_points);
    deadline_in(param_int("review_days") * 24 * 60);
}

fn do_answer(args) {
    if !teaches(this.subject) || this.steps[0].state != "wait" { throw "отвечает преподаватель этого предмета"; }
    if args.points == () || args.points == "" { throw "введите оценку"; }
    let points = parse_int(args.points);
    if points < 0 || points > max_points(this.part) { throw "оценка — от 0 до " + max_points(this.part); }
    this.steps[0].state = "done";
    if points == this.old {
        status("Оценка оставлена: " + points);
        log("Преподаватель оставил оценку без изменений");
        close();
        return;
    }
    this.offer = points;
    status("Преподаватель предлагает " + this.old + " → " + points + ", ждёт офис регистратора");
    log("Преподаватель предложил " + this.old + " → " + points);
    deadline_in(param_int("review_days") * 24 * 60);
}

fn do_approve(args) {
    if !caller_is("dean") || this.offer == () { throw "сначала отвечает преподаватель"; }
    if points(applicant(), this.subject, this.part) != this.old { throw "оценку уже изменили, нужна новая апелляция"; }
    this.steps[1].state = "done";
    set_points(applicant(), this.subject, this.part, this.offer, true);
    status("Апелляция удовлетворена: " + this.old + " → " + this.offer);
    log("Оценка изменена контрактом: " + this.old + " → " + this.offer);
    close();
}

fn do_reject(args) {
    if !caller_is("dean") || this.offer == () { throw "сначала отвечает преподаватель"; }
    if args.reason == () || args.reason == "" { throw "укажите причину отказа"; }
    this.steps[1].state = "rejected";
    status("Отказано: " + args.reason);
    log("Отказ: " + args.reason);
    close();
}

fn on_deadline() {
    this.overdue = true;
    log("Срок ответа истёк — просрочка записана в блокчейн");
}

fn actions() {
    if this.steps[0].state == "wait" && teaches(this.subject) {
        return [#{ id: "answer", label: "Ответить", fields: [#{ id: "points", label: "Оценка после проверки (сейчас " + this.old + ")", type: "number", required: true }] }];
    }
    if this.offer != () && caller_is("dean") {
        return [#{ id: "approve", label: "Утвердить " + this.old + " → " + this.offer },
                #{ id: "reject", label: "Отказать", danger: true, fields: [#{ id: "reason", label: "Причина отказа", type: "text", required: true }] }];
    }
    []
}
