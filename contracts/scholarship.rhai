// СТИПЕНДИЯ. Ректорат один раз кладёт деньги в кассу контракта. Дальше люди не
// нужны: по всем предметам 70+ — стипендия, по всем 90+ — повышенная.
// Первая выплата сразу, следующие контракт делает сам по расписанию.

fn info() {
    #{
        title: "Стипендия",
        group: "Деньги",
        icon: "💸",
        who: "student",
        summary: "По всем предметам 70+ — стипендия, 90+ — повышенная",
        fields: [],
        params: [
            #{ id: "min_points",    label: "Стипендия: минимум баллов по каждому предмету",  value: "70" },
            #{ id: "high_points",   label: "Повышенная: минимум баллов по каждому предмету", value: "90" },
            #{ id: "amount",        label: "Стипендия, ₸ в месяц",                           value: "52372" },
            #{ id: "high_amount",   label: "Повышенная стипендия, ₸ в месяц",                value: "60228" },
            #{ id: "payments",      label: "Сколько выплат",                                 value: "5" },
            #{ id: "every_minutes", label: "Промежуток между выплатами, минут",              value: "43200" },
            #{ id: "retry_minutes", label: "Если касса пуста, проверять каждые … минут",     value: "10" },
        ],
    }
}

fn open(args) {
    if !is_student(caller()) { throw "стипендию получает только зарегистрированный студент"; }
    let given = memory("given");
    if given == () { given = #{}; }
    if given[caller()] != () { throw "стипендия за этот семестр уже назначена"; }

    let low = 100;
    for subject in subjects() {
        let points = total(caller(), subject);
        if points < 0 { throw "ещё не все оценки: " + subject_name(subject); }
        if points < param_int("min_points") {
            throw "нужно " + param("min_points") + "+ по всем предметам, а по «" + subject_name(subject) + "» — " + points;
        }
        if points < low { low = points; }
    }
    this.high = low >= param_int("high_points");
    this.amount = if this.high { param_int("high_amount") } else { param_int("amount") };
    this.paid = 0;
    this.deadline_label = "следующая выплата";
    given[caller()] = case_id();
    remember("given", given);
    log("Контракт проверил оценки: минимум " + low + " баллов. " + if this.high { "Повышенная стипендия" } else { "Обычная стипендия" });
    this.pay_next();
}

fn pay_next() {
    let name = if this.high { "Повышенная стипендия" } else { "Стипендия" };
    let all = param_int("payments");
    if pool() < this.amount {
        // Денег в кассе мало: студент не теряет выплату, контракт попробует ещё раз.
        status(name + ": в кассе не хватает денег, ждём пополнения");
        log("В кассе контракта не хватает денег, выплата отложена");
        deadline_in(param_int("retry_minutes"));
        return;
    }
    pool_pay(applicant(), this.amount);
    this.paid += 1;
    log("Выплата " + this.paid + " из " + all + ": " + tenge(this.amount));
    if this.paid >= all {
        status(name + ": выплачена полностью");
        close();
    } else {
        status(name + ": выплачено " + this.paid + " из " + all);
        deadline_in(param_int("every_minutes"));
    }
}

fn on_deadline() { this.pay_next(); }

fn actions() { [] }
