// МЕМОРАНДУМЫ И ПРИКАЗЫ. В блокчейне лежит отпечаток PDF, а не сам файл.
// Меморандум действует, когда подписали обе стороны, приказ — сразу.
// Партнёр подписывает по ссылке-приглашению своим ключом.

fn info() {
    #{
        title: "Меморандум или приказ",
        group: "Администрация",
        icon: "🤝",
        who: "rector",
        summary: "Подписи сторон и срок действия, файл проверяется по отпечатку",
        fields: [
            #{ id: "kind", label: "Что подписываем", type: "select", required: true, options: [
                #{ id: "memo", title: "Меморандум с партнёром" }, #{ id: "order", title: "Приказ ректора" } ] },
            #{ id: "title", label: "Название", type: "text", required: true },
            #{ id: "file_hash", label: "Файл PDF (останется у вас)", type: "file", required: true },
            #{ id: "partner", label: "Партнёр", type: "text", when: "memo" },
            #{ id: "valid_to", label: "Действует до", type: "date", required: true },
        ],
        params: [],
    }
}

fn open(args) {
    if !caller_is("rector") { throw "меморандумы и приказы подписывает ректорат"; }
    if args.title == () || args.title == "" { throw "укажите название"; }
    if args.file_hash == () || !is_hash(args.file_hash) { throw "выберите файл"; }
    if args.valid_to == () || args.valid_to == "" { throw "укажите срок действия"; }
    this.kind = args.kind;
    this.title = args.title;
    this.file_hash = args.file_hash;
    this.valid_to = parse_int(args.valid_to);
    deadline_at(this.valid_to);
    switch args.kind {
        "order" => {
            this.steps = [#{ role: "rector", state: "done" }];
            this.active = true;
            status("Приказ действует");
            log("Ректорат подписал приказ");
        }
        "memo" => {
            if args.partner == () || args.partner == "" { throw "укажите партнёра"; }
            if args.invite_hash == () || !is_hash(args.invite_hash) { throw "нет приглашения для партнёра"; }
            this.partner = args.partner;
            this.invite_hash = args.invite_hash;
            this.steps = [#{ role: "rector", state: "done" }, #{ role: "partner", state: "wait" }];
            status("Ждёт подписи партнёра: " + args.partner);
            log("Университет подписал");
        }
        _ => throw "выберите, что подписываем",
    }
}

// Партнёр доказывает, что приглашали именно его: предъявляет секрет из ссылки.
fn do_sign(args) {
    if this.kind != "memo" || this.active == true { throw "подпись уже не нужна"; }
    if args.invite == () || sha256(args.invite) != this.invite_hash { throw "приглашение не подходит к этому меморандуму"; }
    if args.file_hash != this.file_hash { throw "файл отличается от того, что подписал университет"; }
    if args.person == () || args.person == "" { throw "укажите, кто подписывает"; }
    this.partner_key = caller();
    this.partner_person = args.person;
    this.steps[1].state = "done";
    this.active = true;
    status("Действует, подписан обеими сторонами");
    log("Партнёр подписал: " + args.person);
}

fn do_terminate(args) {
    if !caller_is("rector") && caller() != this.partner_key { throw "расторгнуть может только одна из сторон"; }
    if args.reason == () || args.reason == "" { throw "укажите причину"; }
    this.active = false;
    status("Прекращён: " + args.reason);
    log("Прекращён: " + args.reason);
    close();
}

fn on_deadline() {
    if this.active == true {
        status("Срок действия закончился");
        log("Срок действия закончился");
    } else {
        status("Партнёр не подписал в срок");
        log("Партнёр не подписал в срок");
    }
    this.active = false;
    close();
}

fn actions() {
    if !caller_is("rector") { return []; }
    [#{ id: "terminate", label: "Прекратить действие", danger: true, fields: [#{ id: "reason", label: "Причина", type: "text", required: true }] }]
}
