// Вкладки кабинетов, которые работают со смарт-контрактами и деньгами:
// входящие, зарплата, сотрудники, меморандумы, выборы, счета, контракты.

import { api, $, esc, short, fmtTime, signed, tenge, toast, shareLink } from '/static/common.js';
import { formFields, wireForm, readForm, renderCases, wireCaseActions } from '/static/cases.js';
import { renderSupply } from '/static/explorer.js';

export function cabinetTabs({ me, action, every, timers }) {
  const has = (role) => me.roles.includes(role);
  const post = (path, body) => api(path, { method: 'POST', body: body || {} });

  // ---------- дела ----------

  let contracts = [];
  async function loadContracts() {
    contracts = await api('/api/contracts');
    return contracts;
  }
  const contract = (id) => contracts.find((c) => c.id === id);
  const missing = '<p class="muted">Контракт ещё не развёрнут: это делает ректорат на вкладке «Контракты».</p>';

  async function loadCases() {
    const r = await api('/api/admin/cases');
    $('#inbox-count').textContent = r.inbox;
    $('#inbox-count').classList.toggle('hidden', !r.inbox);
    return r.cases;
  }

  // Эти дела живут на своих вкладках, во входящих они нужны, только если ждут.
  const OWN_TAB = { memorandum: 'memos', payroll: 'payroll', election: 'elections' };

  async function renderInbox() {
    const cases = await loadCases();
    const rest = cases.filter((c) => !c.inbox && !($(`#tabs [data-tab="${OWN_TAB[c.contract]}"]:not(.hidden)`)));
    renderCases($('#inbox'), cases.filter((c) => c.inbox), 'Сейчас никто не ждёт. Новые заявки появятся здесь сами.');
    renderCases($('#inbox-rest'), rest, 'Других дел пока нет.');
  }

  async function callCase(id, act, args, label) {
    try {
      const values = await args();
      if (!confirm(`${label}?`)) return;
      const r = await action(post(`/api/admin/cases/${id}/${act}`, values), 'Подписано и отправлено в сеть');
      if (r) document.querySelectorAll('[data-snapshot]').forEach((el) => { delete el.dataset.snapshot; });
      refreshers[current]?.();
    } catch (e) {
      toast(e.message, true);
    }
  }
  ['#inbox', '#inbox-rest', '#payrolls', '#memos'].forEach((sel) => wireCaseActions($(sel), callCase));

  /// Рисует форму контракта один раз: повторный опрос не стирает введённое.
  function mountForm(form, id, ctx, button) {
    const c = contract(id);
    if (!c) { form.innerHTML = missing; form.dataset.ready = ''; return; }
    const key = JSON.stringify([c.version, ctx]);
    if (form.dataset.ready === key) return;
    form.dataset.ready = key;
    form.innerHTML = `${formFields(c.fields, ctx)}<button type="submit" style="margin-top:14px">${button}</button>`;
    wireForm(form);
  }

  /// Отправляет форму контракта и возвращает ответ узла.
  async function openCase(form, id, okMessage) {
    const btn = form.querySelector('button[type=submit]');
    btn.disabled = true;
    try {
      const { args } = await readForm(form);
      const r = await action(post('/api/admin/cases', { contract: id, args }), okMessage);
      if (r) { form.dataset.ready = ''; refreshers[current]?.(); }
      return r;
    } catch (e) {
      toast(e.message, true);
      return null;
    } finally {
      btn.disabled = false;
    }
  }

  // ---------- зарплата ----------

  let employees = [];
  async function renderPayroll() {
    await loadContracts();
    employees = await api('/api/admin/employees');
    const form = $('#payroll-form');
    mountForm(form, 'payroll', { employees: employees.map(({ balance, ...e }) => e) }, 'Подписать и передать в ректорат');
    const period = form.querySelector('[data-field=period]');
    if (period && !period.value) period.value = new Date().toISOString().slice(0, 7);
    renderCases($('#payrolls'), (await loadCases()).filter((c) => c.contract === 'payroll'), 'Ведомостей пока нет.');
  }
  $('#payroll-form').onsubmit = (e) => {
    e.preventDefault();
    openCase(e.target, 'payroll', 'Ведомость подписана и ждёт ректорат');
  };

  // ---------- сотрудники ----------

  const EMPLOYEE_STATUS = {
    requested: '<span class="badge warn">ждёт оформления</span>',
    approving: '<span class="badge">ждёт блока</span>',
    registered: '<span class="badge ok">оформлен</span>',
    staff: '<span class="badge">владелец кабинета, не оформлен</span>',
  };
  async function renderEmployees() {
    employees = await api('/api/admin/employees');
    $('#employees').innerHTML = `<tr><th>Имя</th><th>Должность</th><th>Ключ</th><th>Статус</th><th>На счёте</th><th></th></tr>
      ${employees.map((e) => `<tr><td>${esc(e.name)}</td><td>${esc(e.position || 'кабинет')}</td><td class="mono">${short(e.key)}</td>
        <td>${EMPLOYEE_STATUS[e.status] || ''}</td><td>${tenge(e.balance)}</td>
        <td>${['requested', 'staff'].includes(e.status) && has('accountant') ? `<button class="small${e.status === 'staff' ? ' secondary' : ''}" data-hire="${esc(e.key)}">Оформить</button>` : ''}</td></tr>`).join('')}`;
  }
  $('#employees').onclick = async (e) => {
    const key = e.target.dataset?.hire;
    if (!key) return;
    e.target.disabled = true;
    await action(post(`/api/admin/employees/${key}/approve`), 'Сотрудник оформлен: запись уходит в блок');
    renderEmployees();
  };

  // ---------- меморандумы и приказы ----------

  const inviteUrl = (c) => `${$('[data-register-url]').textContent.replace(/\/$/, '')}/partner?c=${c.id}#${c.invite}`;
  const verifyUrl = (c) => `${$('[data-register-url]').textContent.replace(/\/$/, '')}/verify?c=${c.id}`;

  async function renderMemos() {
    await loadContracts();
    mountForm($('#memo-form'), 'memorandum', {}, 'Подписать');
    renderCases($('#memos'), (await loadCases()).filter((c) => c.contract === 'memorandum'), 'Документов пока нет.', (c) => `
      <div class="row">${c.invite && !c.data.active && !c.closed
        ? `<button class="small" data-invite="${esc(inviteUrl(c))}">Ссылка для партнёра</button>` : ''}
        <button class="small secondary" data-invite="${esc(verifyUrl(c))}">QR для проверки</button></div>
      <div class="invite"></div>`);
  }
  $('#memo-form').onsubmit = async (e) => {
    e.preventDefault();
    const r = await openCase(e.target, 'memorandum', 'Подписано и отправлено в сеть');
    if (r?.invite_url) shareLink('Меморандум на подпись', r.invite_url);
  };
  $('#memos').addEventListener('click', async (e) => {
    const url = e.target.dataset?.invite;
    if (!url) return;
    const box = e.target.closest('.case').querySelector('.invite');
    if (box.dataset.url === url) { box.innerHTML = ''; box.dataset.url = ''; return; }
    const r = await action(api(`/api/admin/qr?data=${encodeURIComponent(url)}`));
    if (!r) return;
    box.dataset.url = url;
    box.innerHTML = `<div class="row" style="align-items:flex-start"><div class="reg-qr">${r.qr_svg}</div>
      <p class="mono small spacer"><a href="${esc(url)}" target="_blank">${esc(url)}</a></p></div>`;
  });

  // ---------- выборы ----------

  async function renderElections() {
    await loadContracts();
    const form = $('#election-form');
    mountForm(form, 'election', {}, 'Объявить выборы');
    const title = form.querySelector('[data-field=title]');
    const minutes = form.querySelector('[data-field=minutes]');
    if (title && !title.value) title.value = 'Выборы студенческого президента';
    if (minutes && !minutes.value) minutes.value = 10;
    const list = (await loadCases()).filter((c) => c.contract === 'election');
    $('#elections').innerHTML = list.map((c) => {
      const d = c.data;
      const total = d.candidates.reduce((sum, x) => sum + x.votes, 0);
      return `<div class="card"><div class="row"><h2 class="spacer" style="margin:0">${esc(c.title)}</h2>${c.closed ? '<span class="badge">завершены</span>' : '<span class="badge ok">идут</span>'}</div>
        <p>${esc(c.status)}${c.closed ? '' : ` · до ${fmtTime(c.deadline)}`}</p>
        <p class="small muted">Бюллетеней выдано: ${d.ballots} · голосов подано: ${d.used}</p>
        ${c.closed ? d.candidates.map((x) => `<div class="vote-row"><div class="row"><span class="spacer">${esc(x.name)}${d.winner === x.name ? ' <span class="badge ok">победа</span>' : ''}</span><b>${x.votes}</b></div>
          <div class="vote-bar"><span style="width:${total ? Math.round((x.votes / total) * 100) : 0}%"></span></div></div>`).join('')
          : `<p class="small muted">Кандидаты: ${d.candidates.map((x) => esc(x.name)).join(', ')}. Итог подведёт сам контракт, когда кончится время.</p>`}
      </div>`;
    }).join('');
  }
  $('#election-form').onsubmit = (e) => {
    e.preventDefault();
    openCase(e.target, 'election', 'Выборы объявлены: студенты видят их на телефоне');
  };

  // ---------- деньги ----------

  async function renderMoney() {
    const [r, supply] = await Promise.all([api('/api/admin/accounts'), api('/api/money')]);
    $('#issue-card').classList.toggle('hidden', !has('issuer'));
    $('#fund-card').classList.toggle('hidden', !has('rector'));
    if (has('rector') && !$('#fund-contract').options.length) {
      await loadContracts();
      $('#fund-contract').innerHTML = contracts
        .sort((a, b) => (b.id === 'scholarship') - (a.id === 'scholarship'))
        .map((c) => `<option value="${esc(c.id)}">${esc(c.title)}</option>`).join('');
    }
    $('#debts-card').classList.toggle('hidden', !has('rector') || !r.debts.length);
    $('#debts').innerHTML = `<tr><th>Кому</th><th>За что</th><th>Сумма</th></tr>
      ${r.debts.map((d) => `<tr><td>${esc(d.name)}</td><td>${esc(d.reason)}</td><td>${tenge(d.amount)}</td></tr>`).join('')}`;
    const box = $('#accounts');
    const snapshot = JSON.stringify(r.accounts);
    if (box.dataset.snapshot !== snapshot) {
      box.dataset.snapshot = snapshot;
      box.innerHTML = r.accounts.map((a) => `<div class="card">
        <div class="row"><h2 class="spacer" style="margin:0">${esc(a.name)}</h2>
          ${a.free ? `<button class="small secondary" data-redeem="${esc(a.id)}" data-max="${a.free}">Вывести в обычные тенге</button>` : ''}</div>
        <div class="balance">${tenge(a.free + a.marked)}</div>
        <details ${r.accounts.length === 1 ? 'open' : ''}><summary class="small muted">Движения: ${a.history.length}</summary>
          ${a.history.map((h) => `<div class="list-item"><div class="spacer">${esc(h.description)}<div class="small muted">${h.pending ? 'ждёт блока' : h.block != null ? `${fmtTime(h.time)} · блок #${h.block}` : 'записан в genesis.json'}</div></div>${signed(h.amount)}</div>`).join('') || '<p class="muted">Движений пока нет.</p>'}
        </details></div>`).join('');
    }
    $('#supply').innerHTML = renderSupply(supply);
  }
  $('#issue-form').onsubmit = async (e) => {
    e.preventDefault();
    const amount = Number($('#issue-amount').value);
    if (!confirm(`Выпустить ${tenge(amount)} на счёт университета?`)) return;
    const r = await action(post('/api/admin/issue', { amount, basis: $('#issue-basis').value }), 'Выпуск подписан');
    if (r) { $('#issue-basis').value = ''; renderMoney(); }
  };
  $('#fund-form').onsubmit = async (e) => {
    e.preventDefault();
    const id = $('#fund-contract').value;
    await action(post(`/api/admin/contracts/${id}/fund`, { amount: Number($('#fund-amount').value) }), 'Деньги отправлены в кассу контракта');
    renderMoney();
  };
  $('#accounts').onclick = async (e) => {
    const { redeem, max } = e.target.dataset || {};
    if (!redeem) return;
    const amount = Number(prompt(`Сколько вывести? Доступно ${tenge(max)}`, max));
    if (!amount) return;
    await action(post('/api/admin/redeem', { account: redeem, amount }), 'Погашение подписано');
    renderMoney();
  };

  // ---------- контракты ----------

  const NEW_CONTRACT = `// НОВЫЙ КОНТРАКТ: заявка с одной подписью.

fn info() {
    #{
        title: "Служебная записка",
        group: "Заявки",
        icon: "📬",
        who: "student",
        summary: "Подписывает офис регистратора",
        fields: [#{ id: "topic", label: "О чём заявка", type: "text", required: true }],
        params: [#{ id: "review_days", label: "Срок ответа, дней", value: "3" }],
    }
}

fn open(args) {
    if !is_student(caller()) { throw "заявку подаёт студент"; }
    if args.topic == () { throw "напишите, о чём заявка"; }
    this.topic = args.topic;
    this.steps = [#{ role: "dean", state: "wait" }];
    status("Ждёт подписи");
    deadline_in(param_int("review_days") * 24 * 60);
}

fn do_approve(args) {
    if !caller_is("dean") { throw "подписывает офис регистратора"; }
    this.steps[0].state = "done";
    status("Согласовано");
    log("Согласовано");
    close();
}

fn on_deadline() {
    this.overdue = true;
    log("Срок ответа истёк");
}

fn actions() {
    if caller_is("dean") { [#{ id: "approve", label: "Согласовать" }] } else { [] }
}
`;

  async function renderContracts() {
    await loadContracts();
    $('#contracts').innerHTML = contracts.length
      ? `<tr><th></th><th>Контракт</th><th>Дел</th><th>Касса</th><th>Версия</th><th></th></tr>
        ${contracts.map((c) => `<tr><td class="case-icon">${esc(c.icon)}</td><td><b>${esc(c.title)}</b><div class="small muted">${esc(c.summary)}</div></td>
          <td>${c.cases}</td><td>${c.pool ? tenge(c.pool) : '—'}</td><td>${c.version}${c.block == null ? ' <span class="badge warn">ждёт блока</span>' : ''}</td>
          <td><button class="small secondary" data-edit="${esc(c.id)}">Код и параметры</button></td></tr>`).join('')}`
      : '<tr><td class="muted">Контрактов ещё нет. Нажмите «Развернуть стандартные».</td></tr>';
  }
  async function editContract(id) {
    const c = id ? await action(api(`/api/contracts/${id}`)) : { id: '', title: 'Новый контракт', params: [], code: NEW_CONTRACT, version: 0 };
    if (!c) return;
    $('#contract-title').textContent = `${c.title}${c.version ? ` · версия ${c.version}` : ''}`;
    $('#contract-id').value = c.id;
    $('#contract-id').readOnly = Boolean(id);
    $('#contract-code').value = c.code;
    $('#contract-params').innerHTML = c.params.length
      ? `<h3>Параметры</h3>${c.params.map((p) => `<label>${esc(p.label)}</label><input data-param="${esc(p.id)}" value="${esc(p.value)}" style="max-width:260px">`).join('')}` : '';
    $('#contract-deploy').textContent = c.version ? `Подписать и развернуть версию ${c.version + 1}` : 'Подписать и развернуть';
    $('#contract-editor').classList.remove('hidden');
    $('#contract-editor').scrollIntoView({ behavior: 'smooth' });
  }
  $('#contracts').onclick = (e) => { if (e.target.dataset?.edit) editContract(e.target.dataset.edit); };
  $('#contract-new').onclick = () => editContract('');
  $('#contract-close').onclick = () => $('#contract-editor').classList.add('hidden');
  $('#contract-editor').onsubmit = async (e) => {
    e.preventDefault();
    const params = Object.fromEntries([...document.querySelectorAll('[data-param]')].map((i) => [i.dataset.param, i.value.trim()]));
    const r = await action(
      post('/api/admin/contracts', { id: $('#contract-id').value.trim(), code: $('#contract-code').value, params }),
      'Контракт подписан и отправлен в сеть',
    );
    if (r) { $('#contract-editor').classList.add('hidden'); renderContracts(); }
  };
  $('#deploy-standard').onclick = async () => {
    const r = await action(post('/api/admin/contracts/standard'));
    if (r) toast(r.deployed.length ? `Развёрнуто контрактов: ${r.deployed.length}` : 'Все стандартные контракты уже в сети');
    renderContracts();
  };

  // ---------- переключение ----------

  const refreshers = {
    inbox: renderInbox,
    payroll: renderPayroll,
    employees: renderEmployees,
    memos: renderMemos,
    elections: renderElections,
    money: renderMoney,
    contracts: renderContracts,
  };
  let current = null;
  const safe = (fn) => () => fn().catch((e) => {
    toast(e.message, true);
    if (e.status === 401) location.reload();
  });

  // Счётчик входящих виден на любой вкладке.
  if ($('#tabs [data-tab=inbox]:not(.hidden)')) every('inbox-count', safe(loadCases), 5000);

  return (tab) => {
    clearInterval(timers.cabinet);
    current = tab;
    if (refreshers[tab]) every('cabinet', safe(refreshers[tab]), 3000);
  };
}
