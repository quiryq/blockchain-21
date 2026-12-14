// АНКЕТА ВЫПУСКНИКА. Ответы — персональные данные: они остаются на узле
// университета, а в блокчейне только отметка, что анкета сдана, и её хеш.

fn info() {
    #{
        title: "Анкета выпускника",
        group: "Заявки",
        icon: "🧑‍🎓",
        who: "student",
        summary: "Ответы в блокчейн не попадают — только отметка о сдаче",
        fields: [
            #{ id: "job", label: "Место работы или учёбы", type: "text", required: true, secret: true },
            #{ id: "position", label: "Должность или программа", type: "text", secret: true },
            #{ id: "contact", label: "Почта или телефон для связи", type: "text", required: true, secret: true },
        ],
        params: [],
    }
}

fn open(args) {
    if !is_student(caller()) { throw "анкету заполняет только зарегистрированный студент"; }
    let done = memory("done");
    if done == () { done = #{}; }
    if done[caller()] != () { throw "анкета уже сдана"; }
    if args.private_hash == () { throw "заполните анкету"; }
    done[caller()] = true;
    remember("done", done);
    status("Анкета сдана");
    close();
}

fn actions() { [] }
