// ВЫБОРЫ СТУДЕНЧЕСКОГО ПРЕЗИДЕНТА. Один студент — один голос, и голос тайный.
// Избирком подписывает бюллетень вслепую: видит, КТО его получил, но не видит
// ключ, с которого потом придёт голос. Пересчитать итог может любой узел.

fn info() {
    #{
        title: "Выборы студенческого президента",
        group: "Выборы",
        icon: "🗳️",
        who: "election",
        summary: "Тайное голосование: сеть знает, что голосовал студент, но не знает кто",
        fields: [
            #{ id: "title", label: "Название", type: "text", required: true },
            #{ id: "candidates", label: "Кандидаты, каждый с новой строки", type: "textarea", required: true },
            #{ id: "minutes", label: "Сколько идёт голосование, минут", type: "number", required: true },
        ],
        params: [#{ id: "turnout", label: "Минимальная явка, % студентов", value: "10" }],
    }
}

fn open(args) {
    if !caller_is("election") { throw "выборы назначает избирательная комиссия"; }
    if args.title == () || args.title == "" { throw "укажите название"; }
    if args.n == () || !is_election_key(args.n) { throw "нет ключа избиркома"; }
    let names = args.candidates.split("\n").map(|c| { c.trim(); c }).filter(|c| c != "");
    if names.len() < 2 || names.len() > 20 { throw "кандидатов должно быть от 2 до 20"; }
    this.title = args.title;
    this.n = args.n;
    this.candidates = names.map(|c| #{ name: c, votes: 0 });
    this.ballots = #{};   // студент → ослеплённый бюллетень и подпись избиркома
    this.used = #{};      // одноразовые ключи, с которых уже проголосовали
    deadline_in(parse_int(args.minutes));
    status("Идёт голосование");
    log("Выборы начались, кандидатов: " + names.len());
}

// Шаг 1. Студент просит бюллетень. Видно, кто просит, — это проверка права голоса.
fn do_request(args) {
    if !is_student(caller()) { throw "голосуют только зарегистрированные студенты"; }
    if this.ballots[caller()] != () { throw "вы уже получили бюллетень"; }
    if args.blinded == () { throw "нет бюллетеня"; }
    this.ballots[caller()] = #{ blinded: args.blinded };
}

// Шаг 2. Избирком подписывает вслепую. Сеть проверяет, что подпись честная.
fn do_grant(args) {
    if !caller_is("election") { throw "бюллетени подписывает избирком"; }
    let ballot = this.ballots[args.voter];
    if ballot == () || ballot.signature != () { throw "такой бюллетень не ждёт подписи"; }
    if !blind_signature_ok(this.n, ballot.blinded, args.signature) { throw "подпись избиркома неверна"; }
    this.ballots[args.voter].signature = args.signature;
}

// Шаг 3. Голос приходит с одноразового ключа: кто это — неизвестно никому.
fn do_vote(args) {
    if this.used[caller()] != () { throw "с этого бюллетеня уже проголосовали"; }
    if args.credential == () || !credential_ok(this.n, args.credential) { throw "бюллетень не подписан избиркомом"; }
    // Даже с украденным ключом комиссии лишних бюллетеней не напечатать.
    let issued = this.ballots.values().filter(|b| b.signature != ()).len();
    if this.used.len() >= issued { throw "голосов стало бы больше, чем выдано бюллетеней"; }
    let i = parse_int(args.candidate);
    if i < 0 || i >= this.candidates.len() { throw "нет такого кандидата"; }
    this.used[caller()] = true;
    this.candidates[i].votes += 1;
}

fn on_deadline() {
    let total = this.used.len();
    let best = 0;
    let winners = [];
    for c in this.candidates {
        if c.votes > best { best = c.votes; winners = [c.name]; }
        else if c.votes == best { winners.push(c.name); }
    }
    this.total = total;
    if total == 0 || total * 100 < students_count() * param_int("turnout") {
        status("Выборы не состоялись: явка ниже " + param("turnout") + "%");
    } else if winners.len() > 1 {
        status("Ничья, нужен второй тур");
        this.tie = winners;
    } else {
        this.winner = winners[0];
        status("Победил(а): " + winners[0]);
    }
    log("Голосование окончено, голосов: " + total);
    close();
}

fn actions() { [] }
