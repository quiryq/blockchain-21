// ОБХОДНОЙ ЛИСТ. Отделы подписывают одновременно, ходить по кабинетам не нужно.
// Офис регистратора подписывает последним, за этим следит контракт.

fn info() {
    #{
        title: "Обходной лист",
        group: "Заявки",
        icon: "✅",
        who: "student",
        summary: "Все отделы подписывают онлайн и одновременно",
        fields: [#{ id: "kind", label: "Какой обходной", type: "select", required: true, options: [
            #{ id: "full", title: "Обходной лист" }, #{ id: "military", title: "Обходной военкомат" } ] }],
        params: [],
    }
}

fn open(args) {
    if !is_student(caller()) { throw "обходной лист открывает только зарегистрированный студент"; }
    let roles = switch args.kind {
        "full" => ["library", "accountant", "dorm", "military", "dean"],
        "military" => ["military", "dean"],
        _ => throw "выберите, какой обходной нужен",
    };
    this.kind = args.kind;
    this.title = if args.kind == "full" { "Обходной лист" } else { "Обходной военкомат" };
    this.steps = roles.map(|r| #{ role: r, state: "wait" });
    this.progress();
}

fn progress() {
    let done = this.steps.filter(|s| s.state == "done").len();
    status(this.title + ": подписали " + done + " из " + this.steps.len());
}

// Номер шага того, кто смотрит, или -1.
fn my_step() {
    let last = this.steps.len() - 1;
    for (step, i) in this.steps {
        if step.state != "done" && caller_is(step.role) {
            if i == last && this.steps.filter(|s| s.state == "done").len() < last { return -1; }
            return i;
        }
    }
    -1
}

fn do_sign(args) {
    let i = this.my_step();
    if i < 0 { throw "сейчас ждём не вас: офис регистратора подписывает последним"; }
    if this.steps[i].role == "accountant" && held_by(applicant()) > 0 {
        throw "у студента деньги под холдом в других заявках — сначала закройте их";
    }
    this.steps[i].state = "done";
    this.steps[i].remove("note");
    log("Подписано");
    this.progress();
    if this.steps.filter(|s| s.state == "done").len() == this.steps.len() {
        this.document = issue("obhodnoy", this.title, #{ "Подписей": "" + this.steps.len() }, 0);
        status(this.title + " закрыт");
        log("Все подписали, выдан документ " + this.document);
        close();
    }
}

fn do_debt(args) {
    let i = this.my_step();
    if i < 0 { throw "сейчас ждём не вас"; }
    if args.note == () || args.note == "" { throw "напишите, что нужно сдать"; }
    this.steps[i].state = "debt";
    this.steps[i].note = args.note;
    log("Есть долг: " + args.note);
    this.progress();
}

fn on_deadline() { }

fn actions() {
    if this.my_step() < 0 { return []; }
    [#{ id: "sign", label: "Подписать" },
     #{ id: "debt", label: "Есть долг", danger: true, fields: [#{ id: "note", label: "Что нужно сдать", type: "text", required: true }] }]
}
