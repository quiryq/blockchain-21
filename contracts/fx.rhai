// ОПЛАТА FX. Предмет закрыт на 25–49 баллов — студент платит за пересдачу.
// Деньги лежат в контракте: экзамен прошёл — уходят университету,
// экзамена не было в срок — возвращаются.

fn info() {
    #{
        title: "Запрос допуска к экзамену FX",
        group: "Заявки",
        icon: "📝",
        who: "student",
        summary: "Оплата пересдачи: деньги уйдут университету только после экзамена",
        fields: [#{ id: "subject", label: "Предмет", type: "subject", required: true }],
        params: [
            #{ id: "price_per_credit", label: "Цена за кредит, ₸", value: "300" },
            #{ id: "exam_days", label: "Срок на экзамен, дней", value: "14" },
        ],
    }
}

fn open(args) {
    if !is_student(caller()) { throw "заявку может подать только зарегистрированный студент"; }
    if args.subject == () || !is_subject(args.subject) { throw "выберите предмет"; }
    let total = total(caller(), args.subject);
    if total < 0 { throw "по предмету ещё стоят не все оценки"; }
    if total >= 50 { throw "предмет сдан на " + total + " баллов, пересдача не нужна"; }
    if total < 25 { throw "итог " + total + " баллов — это F: пересдачи нет, предмет изучается заново"; }
    let paid = memory("paid");
    if paid == () { paid = #{}; }
    let mark = caller() + "/" + args.subject;
    if paid[mark] != () { throw "по этому предмету FX уже оплачен"; }
    paid[mark] = case_id();
    remember("paid", paid);

    let price = credits(args.subject) * param_int("price_per_credit");
    hold(price);
    this.subject = args.subject;
    this.before = total;
    this.steps = [#{ role: "dean", state: "wait" }, #{ role: "teacher", state: "wait" }];
    status("Ждёт допуска: " + subject_name(args.subject));
    log("Итог " + total + " баллов (FX). Оплата " + tenge(price) + " под холдом");
    deadline_in(param_int("exam_days") * 24 * 60);
}

fn forget() {
    let paid = memory("paid");
    paid.remove(applicant() + "/" + this.subject);
    remember("paid", paid);
}

fn do_approve(args) {
    if !caller_is("dean") || this.steps[0].state != "wait" { throw "допуск выдаёт офис регистратора"; }
    this.steps[0].state = "done";
    status("Допущен к экзамену: " + subject_name(this.subject));
    log("Допуск выдан");
}

fn do_reject(args) {
    if !caller_is("dean") || this.steps[0].state != "wait" { throw "допуск выдаёт офис регистратора"; }
    if args.reason == () || args.reason == "" { throw "укажите причину отказа"; }
    this.steps[0].state = "rejected";
    this.forget();
    refund();
    status("Отказано: " + args.reason);
    log("Отказ, деньги возвращены: " + args.reason);
    close();
}

fn do_result(args) {
    if !teaches(this.subject) || this.steps[0].state != "done" { throw "результат ставит преподаватель предмета после допуска"; }
    if args.points == () || args.points == "" { throw "введите баллы"; }
    let points = parse_int(args.points);
    let old = points(applicant(), this.subject, "Final");
    this.steps[1].state = "done";
    // Пересдача за деньги: оценка меняется, но тенге за баллы не доплачиваются.
    if points != old { set_points(applicant(), this.subject, "Final", points, false); }
    pay("university", held());
    let after = total(applicant(), this.subject);
    status("Пересдача: было " + this.before + ", стало " + after);
    log("Финал " + old + " → " + points + ". Оплата ушла университету");
    close();
}

fn on_deadline() {
    this.forget();
    refund();
    status("Экзамена не было в срок, деньги возвращены");
    log("Экзамен не состоялся: контракт сам вернул оплату");
    close();
}

fn actions() {
    if caller_is("dean") && this.steps[0].state == "wait" {
        return [#{ id: "approve", label: "Допустить к экзамену" },
                #{ id: "reject", label: "Отказать", danger: true, fields: [#{ id: "reason", label: "Причина отказа", type: "text", required: true }] }];
    }
    if teaches(this.subject) && this.steps[0].state == "done" {
        return [#{ id: "result", label: "Поставить результат", fields: [#{ id: "points", label: "Финал после пересдачи (0–40)", type: "number", required: true }] }];
    }
    []
}
