// Телефон студента или сотрудника: регистрация, отметка по QR, счёт
// в цифровых тенге, учёба, запросы (смарт-контракты), оплата и выборы.

import {
  api, $, esc, short, fmtTime, fmtClock, fmtLeft, fmtDate, signed, tenge, toast, setupTabs, renderTranscript,
  sha256File, onTimeBadge, getPosition, shareLink,
} from '/static/common.js';
import {
  loadIdentity, createIdentity, forgetIdentity, generateIdentity, sign, signTx, sealPrivate, saveItem, loadItem,
  checkinMessage, purchaseMessage, parkingMessage, transcriptAccessMessage, submissionMessage,
} from '/static/crypto.js';
import { formFields, wireForm, readForm, renderCases, wireCaseActions } from '/static/cases.js';
import { blind, unblind } from '/static/ballot.js';

const params = new URLSearchParams(location.search);
const lesson = params.get('lesson');
const code = params.get('code');
// У пары включена геозона: перед отметкой нужна геопозиция телефона.
const needGeo = params.get('geo') === '1';
// Ссылка «переведите мне»: ключ получателя в адресе, имя — после #.
const payTo = params.get('pay');
const payName = decodeURIComponent(location.hash.slice(1) || '');

// Установка как приложение (PWA). Без service worker страница тоже работает.
if ('serviceWorker' in navigator) {
  navigator.serviceWorker.register('/sw.js').catch(() => {});
}

let me = null;        // ключ из IndexedDB
let data = null;      // последний ответ /api/student/{key}
let info = null;      // /api/info: предметы, части семестра, тарифы
let contracts = [];
let shop = [];
let tariff = null;    // тариф парковки из /api/info
let transcript = null;
let transcriptLoaded = false;
let pollTimer = null;

const views = ['loading', 'view-register', 'view-waiting', 'view-main'];
function show(view) {
  views.forEach((v) => $('#' + v).classList.toggle('hidden', v !== view));
}

function poll(ms) {
  clearTimeout(pollTimer);
  pollTimer = setTimeout(refresh, ms);
}

async function refresh() {
  try {
    data = await api(`/api/student/${me.publicKey}`, { headers: await ownerHeaders() });
  } catch (e) {
    toast(e.message, true);
    return poll(5000);
  }
  $('#who').textContent = data.name || '';
  switch (data.status) {
    case 'unknown':
      // Ключ есть, а заявки на узле нет (например, данные узла сбросили).
      show('view-register');
      break;
    case 'requested':
    case 'approving':
    case 'migrated':
      show('view-waiting');
      $('#waiting-key').textContent = short(me.publicKey);
      $('#waiting-text').textContent = {
        approving: 'Регистрация подтверждена и попадёт в блок через несколько секунд.',
        migrated: 'Счёт, оценки и бейджи перенесены на ваш новый телефон. Этот ключ больше не используется.',
      }[data.status] || (data.kind === 'employee'
        ? 'Бухгалтерия должна оформить вас в своём кабинете. Страница обновится сама.'
        : 'Преподаватель или офис регистратора подтвердит заявку в своём кабинете. Страница обновится сама.');
      if (data.status !== 'migrated') poll(2000);
      break;
    default:
      show('view-main');
      renderMain();
      // Открыли сразу на вкладке «Учёба» — транскрипт ещё не загружен.
      if (!transcriptLoaded && !$('section[data-tab=study]').classList.contains('hidden')) loadTranscript();
      poll(3000);
  }
  renderCheckin();
}

// ---------- регистрация ----------

$('#reg-kind').addEventListener('change', () => {
  const employee = $('#reg-kind').value === 'employee';
  $('#reg-id-label').textContent = employee ? 'Должность' : 'Номер студенческого';
  $('#reg-hint').classList.toggle('hidden', employee);
});

$('#register-form').addEventListener('submit', async (e) => {
  e.preventDefault();
  const btn = $('#reg-submit');
  const err = $('#reg-error');
  err.classList.add('hidden');
  btn.disabled = true;
  try {
    if (!me) me = await createIdentity();
    await api('/api/register', {
      method: 'POST',
      body: {
        public_key: me.publicKey, name: $('#reg-name').value, student_id: $('#reg-id').value, kind: $('#reg-kind').value,
      },
    });
    await refresh();
  } catch (ex) {
    err.textContent = ex.message;
    err.classList.remove('hidden');
  } finally {
    btn.disabled = false;
  }
});

// ---------- отметка ----------

function renderCheckin() {
  const card = $('#checkin-card');
  if (!lesson || !code) return card.classList.add('hidden');
  card.classList.remove('hidden');
  const btn = $('#checkin-btn');
  const result = $('#checkin-result');
  if (!me || !data || data.status !== 'registered') {
    btn.disabled = true;
    result.className = 'notice warn';
    result.textContent = 'Чтобы отметиться, сначала зарегистрируйтесь и дождитесь подтверждения преподавателя, затем отсканируйте QR-код ещё раз.';
  } else if (result.classList.contains('hidden') || result.classList.contains('warn')) {
    btn.disabled = false;
    result.className = 'notice hidden';
  }
}

$('#checkin-btn').addEventListener('click', async () => {
  const btn = $('#checkin-btn');
  const result = $('#checkin-result');
  btn.disabled = true;
  try {
    let location = null;
    if (needGeo) {
      result.className = 'notice';
      result.textContent = 'Определяю геопозицию…';
      location = await getPosition();
    }
    const signature = await sign(me, checkinMessage(lesson, code, me.publicKey));
    const r = await api('/api/checkin', {
      method: 'POST',
      body: { lesson_id: lesson, code, student: me.publicKey, signature, location },
    });
    result.className = 'notice ok';
    result.textContent = `Вы отмечены: ${r.subject}. ${tenge(2 * info.tenge_per_point)} начислятся, когда преподаватель закроет пару.`;
    btn.classList.add('hidden');
    // Чтобы обновление страницы не пыталось отметиться ещё раз.
    history.replaceState(null, '', '/');
  } catch (e) {
    result.className = 'notice err';
    result.textContent = e.message;
    btn.disabled = false;
  }
});

// ---------- основной экран ----------

/// Операция с номером: берёт свежий номер, подписывает и отправляет.
async function submit(payload, extra = {}) {
  const fresh = await api(`/api/student/${me.publicKey}`);
  const tx = await signTx(me, { ...payload, nonce: fresh.next_nonce });
  return api('/api/tx', { method: 'POST', body: { tx, ...extra } });
}

/// Заголовок «это я»: подпись текущего времени своим ключом. Одна подпись
/// служит минуту, чтобы не подписывать каждое обновление страницы.
let proof = { key: '', ts: 0, value: '' };
async function ownerHeaders() {
  const ts = Math.floor(Date.now() / 1000);
  if (proof.key !== me.publicKey || ts - proof.ts > 60) {
    proof = { key: me.publicKey, ts, value: `${ts}.${await sign(me, transcriptAccessMessage(me.publicKey, ts))}` };
  }
  return { 'x-unicoin-auth': proof.value };
}

const isEmployee = () => data.kind === 'employee';

function renderMain() {
  document.querySelectorAll('[data-student]').forEach((el) => el.classList.toggle('hidden', isEmployee()));
  const tab = document.querySelector('#view-main section[data-tab]:not(.hidden)')?.dataset.tab;
  if (isEmployee() && !['home', 'pay'].includes(tab)) openTab('home');
  $('#my-key').textContent = short(me.publicKey);
  $('#balance').textContent = tenge(data.balance);
  $('#pending-balance').textContent = data.pending_balance !== data.balance
    ? `С учётом операций, которые ещё не попали в блок: ${tenge(data.pending_balance)}`
    : '';
  const line = (label, amount, note) => (amount > 0
    ? `<div><span class="spacer">${label}<span class="small muted"> · ${note}</span></span><b>${tenge(amount)}</b></div>` : '');
  $('#purse').innerHTML = [
    line('Свободные', data.free, 'можно перевести и вывести'),
    line('Маркированные', data.marked, 'магазин, парковка, университет'),
    line('Под холдом', data.held, 'в ваших заявках'),
    line('Ждут пополнения фонда', data.waiting, 'начислены, но не выплачены'),
  ].join('');

  $('#history').innerHTML = data.history.length
    ? data.history.map((h) => `
        <div class="list-item">
          <div class="spacer">
            <div>${esc(h.description)}${h.marked && h.amount > 0 ? ' <span class="badge">маркированные</span>' : ''}</div>
            <div class="small muted">${h.pending ? '<span class="badge warn">ждёт блока</span>' : `${fmtTime(h.time)} · блок #${h.block}`}</div>
          </div>
          ${signed(h.amount)}
        </div>`).join('')
    : `<p class="muted">Пока ничего нет. ${isEmployee() ? 'Сюда придёт зарплата.' : 'Тенге начисляются за пары и оценки.'}</p>`;

  $('#payslips-card').classList.toggle('hidden', !isEmployee() && !data.payslips.length);
  $('#payslips').innerHTML = data.payslips.length
    ? data.payslips.map((p) => `<details class="payslip"><summary><b>${esc(p.period)}</b><span class="spacer"></span>${signed(p.net)}</summary>
        <table><tr><td>Начислено</td><td>${tenge(p.gross)}</td></tr><tr><td>Пенсионный взнос (ОПВ)</td><td>−${tenge(p.opv)}</td></tr>
        <tr><td>Медстрахование (ВОСМС)</td><td>−${tenge(p.vosms)}</td></tr><tr><td>Подоходный налог (ИПН)</td><td>−${tenge(p.ipn)}</td></tr>
        <tr><td><b>На руки</b></td><td><b>${tenge(p.net)}</b></td></tr></table></details>`).join('')
    : '<p class="muted">Зарплаты ещё не было.</p>';

  if (!isEmployee()) renderStudy();
  renderShop();
  renderParking();
  const statusBadge = { pending: '<span class="badge warn">ждёт блока</span>', paid: '<span class="badge">оплачен</span>', issued: '<span class="badge ok">выдан</span>' };
  $('#orders').innerHTML = data.orders.length
    ? data.orders.map((o) => `
        <div class="list-item">
          <div class="spacer"><b class="mono" style="font-size:16px">${esc(o.code)}</b> · ${esc(o.item_name)}
            <div class="small muted">${o.time ? fmtTime(o.time) : ''}</div></div>
          ${statusBadge[o.status] || ''}
        </div>`).join('')
    : '<p class="muted">Заказов пока нет.</p>';
}

function renderStudy() {
  const cell = (v) => (v === null || v === undefined ? '<span class="muted">—</span>' : v);
  $('#grades').innerHTML = `
    <tr><th>Предмет</th><th>Атт 1</th><th>Атт 2</th><th>Финал</th><th>Всего</th></tr>
    ${data.grades.map((g) => `<tr><td>${esc(g.name)}</td><td>${cell(g.att1)}</td><td>${cell(g.att2)}</td><td>${cell(g.final)}</td><td><b>${g.total}</b></td></tr>`).join('')}`;
  $('#attendance').innerHTML = `
    <tr><th>Предмет</th><th>Атт 1</th><th>Атт 2</th><th>Финал</th></tr>
    ${data.attendance.map((a) => `<tr><td>${esc(a.name)}${a.manual ? ` <span class="small muted">(вручную: ${a.manual})</span>` : ''}</td><td>${a.att1}</td><td>${a.att2}</td><td>${a.final}</td></tr>`).join('')}`;

  $('#attendance-note').textContent = `Число посещённых пар по частям семестра: недели 1–7, 8–14 и до экзамена. За пару — ${tenge(2 * info.tenge_per_point)}, три пары подряд по одному предмету — бонус ${tenge(5 * info.tenge_per_point)}.`;

  renderBadges();
  renderAssignments();
  renderScholarship();
  renderRequests();
  renderElections();
}

function renderShop() {
  const available = data.pending_balance;
  const remaining = data.remaining || {};
  $('#shop').innerHTML = shop.map((item) => {
    const left = remaining[item.id];
    const soldOut = left === 0;
    return `
    <div class="item">
      <div>${esc(item.name)}</div>
      <div class="price">${tenge(item.price)}</div>
      ${left != null ? `<div class="small ${soldOut ? 'minus' : 'muted'}">${soldOut ? 'закончился' : `осталось ${left}`}</div>` : ''}
      ${!soldOut && available < item.price ? `<div class="small muted">не хватает ${tenge(item.price - available)}</div>` : ''}
      <button class="small${soldOut || available < item.price ? ' secondary' : ''}" data-buy="${esc(item.id)}" ${soldOut ? 'disabled' : ''}>Купить</button>
    </div>`;
  }).join('');
}

// ---------- переводы ----------

function toggleMoney(which) {
  const boxes = { transfer: '#transfer-form', receive: '#receive-box', redeem: '#redeem-form' };
  Object.entries(boxes).forEach(([id, sel]) => {
    const box = $(sel);
    box.classList.toggle('hidden', id !== which || !box.classList.contains('hidden'));
  });
}

document.querySelectorAll('[data-money]').forEach((btn) => btn.addEventListener('click', async () => {
  toggleMoney(btn.dataset.money);
  if (btn.dataset.money !== 'receive' || $('#receive-box').classList.contains('hidden')) return;
  try {
    const r = await api(`/api/pay-link?student=${me.publicKey}`, { headers: await ownerHeaders() });
    $('#receive-qr').innerHTML = r.qr_svg;
    $('#receive-key').textContent = me.publicKey;
    $('#receive-share').onclick = () => shareLink('Перевод в UniCoin', r.url);
  } catch (e) {
    toast(e.message, true);
  }
}));

/// Открывает форму перевода получателю из QR.
function openTransfer(key, name) {
  openTab('home');
  if (key === me.publicKey) return toast('Это ваш собственный QR', true);
  $('#transfer-form').classList.remove('hidden');
  $('#transfer-to').value = key;
  $('#transfer-name').textContent = name ? `Получатель: ${name}` : '';
  $('#transfer-amount').focus();
  history.replaceState(null, '', '/');
}

$('#transfer-to').addEventListener('input', () => { $('#transfer-name').textContent = ''; });

$('#transfer-form').addEventListener('submit', async (e) => {
  e.preventDefault();
  const to = $('#transfer-to').value.trim().toLowerCase();
  const amount = Number($('#transfer-amount').value);
  const name = $('#transfer-name').textContent.replace('Получатель: ', '') || short(to);
  if (!confirm(`Перевести ${tenge(amount)} получателю ${name}?`)) return;
  try {
    await submit({ type: 'Transfer', to, amount });
    toast('Перевод подписан и отправлен');
    $('#transfer-form').reset();
    $('#transfer-name').textContent = '';
    toggleMoney(null);
    await refresh();
  } catch (ex) {
    toast(ex.message, true);
  }
});

$('#redeem-form').addEventListener('submit', async (e) => {
  e.preventDefault();
  const amount = Number($('#redeem-amount').value);
  if (!confirm(`Вывести ${tenge(amount)}? Цифровые тенге будут погашены.`)) return;
  try {
    await submit({ type: 'Redeem', account: me.publicKey, amount });
    toast('Погашение подписано и отправлено');
    $('#redeem-form').reset();
    toggleMoney(null);
    await refresh();
  } catch (ex) {
    toast(ex.message, true);
  }
});

// ---------- стипендия ----------

const param = (contract, id) => Number(contract.params.find((p) => p.id === id)?.value || 0);

function renderScholarship() {
  const contract = contracts.find((c) => c.id === 'scholarship');
  $('#scholarship-card').classList.toggle('hidden', !contract);
  if (!contract) return;
  const box = $('#scholarship');
  const given = data.cases.find((c) => c.contract === 'scholarship');
  if (given) {
    box.innerHTML = `<div class="notice ${/не хватает/.test(given.status) ? 'warn' : 'ok'}">${esc(given.status)}</div>
      ${given.deadline && !given.closed ? `<p class="small muted">Следующая выплата: ${fmtTime(given.deadline)}. Её сделает сам контракт.</p>` : ''}`;
    return;
  }
  const [low, high] = [param(contract, 'min_points'), param(contract, 'high_points')];
  const rows = data.grades.map((g) => {
    const full = g.att1 != null && g.att2 != null && g.final != null;
    const ok = full && g.total >= low;
    return { ok, html: `<span class="badge ${ok ? 'ok' : full ? 'err' : ''}">${esc(g.name)}: ${full ? g.total : 'ещё не все оценки'}</span>` };
  });
  const ready = rows.every((r) => r.ok);
  box.innerHTML = `
    <p class="small muted">По всем предметам ${low}+ баллов — ${tenge(param(contract, 'amount'))} в месяц, по всем ${high}+ — повышенная, ${tenge(param(contract, 'high_amount'))}. Оценки проверяет контракт, заявления и подписи не нужны.</p>
    <div class="steps">${rows.map((r) => r.html).join('')}</div>
    <button data-scholarship ${ready ? '' : 'disabled'} style="margin-top:12px">${ready ? 'Получить стипендию' : 'Условия пока не выполнены'}</button>`;
}

$('#scholarship').addEventListener('click', async (e) => {
  if (!('scholarship' in (e.target.dataset || {}))) return;
  e.target.disabled = true;
  try {
    await submit({ type: 'OpenCase', contract: 'scholarship', args: {} });
    toast('Контракт проверил оценки и назначил стипендию');
    await refresh();
  } catch (ex) {
    toast(ex.message, true);
    e.target.disabled = false;
  }
});

// ---------- запросы ----------

let currentRequest = null;

async function loadContracts() {
  try {
    contracts = await api('/api/contracts');
  } catch {}
}

function renderRequests() {
  // Стипендия живёт на главной: у неё нет полей, только условия.
  const list = contracts.filter((c) => c.who === 'student' && c.id !== 'scholarship');
  const groups = [...new Set(list.map((c) => c.group))];
  $('#request-list').innerHTML = list.length
    ? groups.map((g) => `<h3>${esc(g)}</h3><div class="request-grid">${list.filter((c) => c.group === g).map((c) => `
        <button class="request" data-request="${esc(c.id)}"><span class="case-icon" aria-hidden="true">${esc(c.icon)}</span>
          <span><b>${esc(c.title)}</b><span class="small muted">${esc(c.summary)}</span></span></button>`).join('')}</div>`).join('')
    : '<p class="muted">Ректорат ещё не развернул контракты.</p>';
  renderCases($('#cases'), data.cases, 'Запросов пока нет.');
  $('#documents-card').classList.toggle('hidden', !data.documents.length);
  const open = new Map([...document.querySelectorAll('#documents [data-qr]')].map((el) => [el.dataset.qr, el.innerHTML]));
  $('#documents').innerHTML = data.documents.map((d) => `
    <div class="list-item" style="flex-wrap:wrap">
      <div class="spacer"><b>${esc(d.title)}</b>
        <div class="small muted">${esc(d.number)} · ${d.block != null ? `${fmtDate(d.time)}, блок #${d.block}` : 'ждёт блока'}${d.valid_until ? ` · до ${fmtDate(d.valid_until)}` : ''}</div></div>
      ${d.block != null ? `<button class="small secondary" data-document="${esc(d.number)}">QR</button>` : ''}
      <div data-qr="${esc(d.number)}" style="flex-basis:100%">${open.get(d.number) || ''}</div>
    </div>`).join('');
}

$('#request-list').addEventListener('click', async (e) => {
  const id = e.target.closest('[data-request]')?.dataset.request;
  const contract = contracts.find((c) => c.id === id);
  if (!contract) return;
  currentRequest = contract;
  if (contract.fields.some((f) => f.type === 'year' || f.type === 'semester') && !transcriptLoaded) await loadTranscript();
  const semesters = (transcript?.semesters || []).map((x) => x.name);
  const current = info.semester_start.slice(0, 4);
  const years = [...new Set(semesters.map((x) => x.match(/\d{4}/)?.[0] || current))];
  const money = contract.params
    .filter((p) => /₸/.test(p.label) && Number(p.value) > 0)
    .map((p) => `${p.label.replace(', ₸', '')}: ${tenge(p.value)}`);
  $('#request-title').textContent = contract.title;
  $('#request-summary').textContent = [contract.summary, ...money].join(' · ');
  $('#request-form').innerHTML = `${formFields(contract.fields, { subjects: info.subjects, parts: info.parts, semesters, years })}
    <button type="submit" class="big" style="margin-top:14px">Подписать и отправить</button>`;
  wireForm($('#request-form'));
  $('#request-new').classList.add('hidden');
  $('#request-form-card').classList.remove('hidden');
  $('#request-form-card').scrollIntoView({ block: 'start' });
});

function closeRequest() {
  currentRequest = null;
  $('#request-form-card').classList.add('hidden');
  $('#request-new').classList.remove('hidden');
}
$('#request-back').addEventListener('click', closeRequest);

$('#request-form').addEventListener('submit', async (e) => {
  e.preventDefault();
  const btn = e.target.querySelector('button[type=submit]');
  btn.disabled = true;
  try {
    const { args, secret } = await readForm(e.target);
    let sealed;
    if (Object.keys(secret).length) {
      const s = await sealPrivate(secret);
      args.private_hash = s.hash;
      sealed = s.sealed;
    }
    await submit({ type: 'OpenCase', contract: currentRequest.id, args }, { private: sealed });
    toast('Запрос подписан и отправлен');
    closeRequest();
    await refresh();
    $('#cases').scrollIntoView({ behavior: 'smooth', block: 'start' });
  } catch (ex) {
    toast(ex.message, true);
  } finally {
    btn.disabled = false;
  }
});

wireCaseActions($('#cases'), async (id, action, args, label) => {
  try {
    if (!confirm(`${label}?`)) return;
    await submit({ type: 'CallCase', case: id, action, args: await args() });
    await refresh();
  } catch (ex) {
    toast(ex.message, true);
  }
});

$('#documents').addEventListener('click', async (e) => {
  const number = e.target.dataset?.document;
  if (!number) return;
  const box = document.querySelector(`[data-qr="${CSS.escape(number)}"]`);
  if (box.innerHTML) { box.innerHTML = ''; return; }
  try {
    const r = await api(`/api/documents/${number}/link?student=${me.publicKey}`, { headers: await ownerHeaders() });
    box.innerHTML = `<div class="reg-qr" style="margin-top:8px">${r.qr_svg}</div>
      <p class="small"><a href="${esc(r.url)}" target="_blank">Открыть документ</a> — по этой ссылке его видно целиком, с вашим именем.</p>`;
  } catch (ex) {
    toast(ex.message, true);
  }
});

// ---------- выборы ----------

const ballots = new Map(); // дело → бюллетень из памяти телефона

async function ballotOf(id) {
  if (!ballots.has(id)) ballots.set(id, await loadItem(`ballot:${id}`));
  return ballots.get(id);
}

async function keepBallot(id, ballot) {
  await saveItem(`ballot:${id}`, ballot);
  ballots.set(id, ballot);
}

/// Итог: полоса на кандидата, победитель отмечен.
function results(d) {
  const total = d.candidates.reduce((sum, c) => sum + c.votes, 0);
  return d.candidates.map((c) => `
    <div class="vote-row"><div class="row"><span class="spacer">${esc(c.name)}${d.winner === c.name ? ' <span class="badge ok">победа</span>' : ''}</span><b>${c.votes}</b></div>
      <div class="vote-bar"><span style="width:${total ? Math.round((c.votes / total) * 100) : 0}%"></span></div></div>`).join('');
}

let shownElections = '';
async function renderElections() {
  const list = data.elections || [];
  const local = await Promise.all(list.map((c) => ballotOf(c.id)));
  const views = list.map((c, i) => {
    const d = c.data;
    const mine = local[i];
    let body;
    if (c.closed) {
      body = `${results(d)}<p class="small muted">Голосов: ${d.used}. Пересчитать может каждый: все бюллетени лежат в блокчейне, без имён.</p>`;
    } else if (mine?.voted != null) {
      body = `<div class="notice ok">Ваш голос отправлен: ${esc(d.candidates[mine.voted].name)}. Это знает только ваш телефон.</div>`;
    } else if (d.my_ballot && !mine) {
      body = '<div class="notice warn">Бюллетень выдан на другом телефоне или в другом браузере. Голосовать можно только оттуда: второго бюллетеня сеть не даст.</div>';
    } else if (!d.my_ballot) {
      body = `<p class="small muted">Шаг 1 из 2. Сеть проверит, что вы студент, и выдаст один бюллетень.</p>
        <button data-ballot="${esc(c.id)}">Получить бюллетень</button>`;
    } else if (!d.my_ballot.signature) {
      body = '<div class="notice">Избирком подписывает бюллетень вслепую…</div>';
    } else {
      body = `<p class="small muted">Шаг 2 из 2. Голос уйдёт с одноразового ключа: сеть не узнает, что это вы.</p>
        ${d.candidates.map((x, n) => `<label class="candidate"><input type="radio" name="vote-${esc(c.id)}" value="${n}"> ${esc(x.name)}</label>`).join('')}
        <button data-vote="${esc(c.id)}" style="margin-top:8px">Проголосовать</button>`;
    }
    return `<div class="card"><div class="row"><h2 class="spacer" style="margin:0">${esc(c.title)}</h2>
        ${c.closed ? '<span class="badge">завершены</span>' : '<span class="badge ok">идут</span>'}</div>
      <p>${esc(c.status)}</p>
      <p class="small muted">Получили бюллетень: ${d.ballots} · проголосовали: ${d.used}${c.closed ? '' : ` · до ${fmtTime(c.deadline)}`}</p>${body}</div>`;
  });
  const html = views.join('') || '<div class="card muted">Выборов сейчас нет. Когда избирательная комиссия их объявит, они появятся здесь.</div>';
  if (html === shownElections) return;
  shownElections = html;
  $('#elections').innerHTML = html;
}

$('#elections').addEventListener('click', async (e) => {
  const { ballot: ask, vote } = e.target.dataset || {};
  const id = ask || vote;
  if (!id) return;
  const election = data.elections.find((c) => c.id === id);
  e.target.disabled = true;
  try {
    if (ask) {
      let mine = await ballotOf(id);
      if (!mine) {
        const key = await generateIdentity();
        mine = { key, ...(await blind(election.data.n, id, key.publicKey)) };
        await keepBallot(id, mine);
      }
      await submit({ type: 'CallCase', case: id, action: 'request', args: { blinded: mine.blinded } });
    } else {
      const choice = document.querySelector(`input[name="vote-${CSS.escape(id)}"]:checked`)?.value;
      if (choice == null) throw new Error('Выберите кандидата');
      if (!confirm(`Голос за «${election.data.candidates[choice].name}». Изменить его потом нельзя. Отправить?`)) return;
      const mine = await ballotOf(id);
      const credential = await unblind(election.data.n, id, mine.key.publicKey, election.data.my_ballot.signature, mine.r);
      // Подписывает одноразовый ключ, у него это первая и последняя операция.
      const tx = await signTx(mine.key, { type: 'CallCase', case: id, action: 'vote', args: { candidate: String(choice), credential }, nonce: 1 });
      await api('/api/tx', { method: 'POST', body: { tx } });
      await keepBallot(id, { ...mine, voted: Number(choice) });
      toast('Голос отправлен');
    }
    await refresh();
  } catch (ex) {
    toast(ex.message, true);
  } finally {
    e.target.disabled = false;
  }
});

// ---------- бейджи ----------

const BADGE_ICONS = {
  'first-lesson': '🎓', streak: '🔥', marathon: '🏃', 'all-parts': '✅',
  excellent: '⭐', 'first-purchase': '🛍️', 'on-time': '⏰', saver: '💰',
};

function renderBadges() {
  const list = data.badges || [];
  const earned = list.filter((b) => b.earned).length;
  $('#badges').innerHTML = list.map((b) => `
    <div class="badge-card${b.earned ? '' : ' off'}" title="${esc(b.description)}">
      <div class="icon" aria-hidden="true">${BADGE_ICONS[b.id] || '🏅'}</div>
      <div class="title">${esc(b.title)}</div>
      <div class="small muted">${b.earned ? (b.block != null ? `блок #${b.block}` : 'ждёт блока') : esc(b.description)}</div>
    </div>`).join('') + `<p class="small muted" style="grid-column:1/-1">Получено ${earned} из ${list.length}.</p>`;
}

// ---------- задания ----------

let shownAssignments = '';
function renderAssignments() {
  const list = data.assignments || [];
  // Не перерисовываем без изменений: иначе сбросился бы выбранный файл.
  const snapshot = JSON.stringify(list);
  if (snapshot === shownAssignments) return;
  shownAssignments = snapshot;
  $('#assignments').innerHTML = list.length
    ? list.map((a) => `
      <div class="list-item" style="flex-direction:column; align-items:stretch">
        <div class="row"><b class="spacer">${esc(a.title)}</b><span class="badge">${esc(a.subject)}</span></div>
        <div class="small muted">Дедлайн: ${fmtTime(a.deadline)}${a.deadline < data.now ? ' · прошёл' : ''}</div>
        ${a.submissions.map((x) => `<div class="small">Сдано: <span class="mono">${x.file_hash.slice(0, 12)}…</span>
          ${x.time ? `${fmtTime(x.time)} · блок #${x.block}` : ''} ${onTimeBadge(x.on_time)}</div>`).join('')}
        <label class="small" style="margin:6px 0 0">${a.submissions.length ? 'Сдать новую версию' : 'Сдать файл'}
          <input type="file" data-assignment="${esc(a.id)}" style="margin-top:4px"></label>
      </div>`).join('')
    : '<p class="muted">Заданий пока нет.</p>';
}

$('#assignments').addEventListener('change', async (e) => {
  const assignment = e.target.dataset?.assignment;
  const file = e.target.files?.[0];
  if (!assignment || !file) return;
  try {
    const fileHash = await sha256File(file);
    if (!confirm(`Сдать «${file.name}»?\nSHA-256: ${fileHash.slice(0, 16)}…\nСам файл с телефона не отправляется.`)) return;
    const signature = await sign(me, submissionMessage(assignment, fileHash, me.publicKey));
    await api('/api/submit', { method: 'POST', body: { student: me.publicKey, assignment, file_hash: fileHash, signature } });
    toast('Хеш файла отправлен — время сдачи зафиксирует ближайший блок');
    shownAssignments = '';
    await refresh();
  } catch (ex) {
    toast(ex.message, true);
  }
});

$('#shop').addEventListener('click', async (e) => {
  const id = e.target.dataset?.buy;
  if (!id) return;
  const item = shop.find((i) => i.id === id);
  if (!confirm(`Купить «${item.name}» за ${tenge(item.price)}?`)) return;
  e.target.disabled = true;
  try {
    // Свежий nonce: прошлая покупка + 1 (с учётом тех, что ещё ждут блока).
    const fresh = await api(`/api/student/${me.publicKey}`);
    const nonce = fresh.next_nonce;
    const signature = await sign(me, purchaseMessage(item.id, item.price, nonce, me.publicKey));
    const r = await api('/api/purchase', {
      method: 'POST',
      body: { student: me.publicKey, item: item.id, price: item.price, nonce, signature },
    });
    const box = $('#order-result');
    box.innerHTML = `<h2>Заказ оформлен: ${esc(item.name)}</h2>
      <div class="order-code">${esc(r.code)}</div>
      <p class="muted small" style="text-align:center">Покажите этот код при получении.</p>`;
    box.classList.remove('hidden');
    box.scrollIntoView({ behavior: 'smooth' });
    await refresh();
  } catch (ex) {
    toast(ex.message, true);
  } finally {
    e.target.disabled = false;
  }
});

// ---------- парковка ----------

try { $('#plate').value = localStorage.getItem('unicoin:plate') || ''; } catch {}

function renderParking() {
  if (!tariff) return;
  const available = data.pending_balance;
  $('#parking-tariff').textContent = `${tenge(tariff.price_per_hour)} за час. Доступно: ${tenge(available)}.`;
  $('#parking-options').innerHTML = tariff.hours.map((h) => {
    const price = h * tariff.price_per_hour;
    return `<button class="${available < price ? 'secondary' : ''}" data-hours="${h}">${h} ч — ${tenge(price)}</button>`;
  }).join('');
  const status = {
    pending: '<span class="badge warn">ждёт блока</span>',
    active: '<span class="badge ok">идёт</span>',
    upcoming: '<span class="badge">начнётся после текущей</span>',
    expired: '<span class="badge">закончилась</span>',
  };
  const list = data.parking || [];
  $('#parking-list').innerHTML = list.length
    ? list.map((p) => `
        <div class="list-item">
          <div class="spacer">
            <b class="mono" style="font-size:16px">${esc(p.plate || '—')}</b> · ${p.hours} ч · ${tenge(p.price)}
            <div class="small muted">${fmtClock(p.start)}–${fmtClock(p.end)}${p.status === 'active' || p.status === 'pending' ? ` · осталось ${fmtLeft(p.end, data.now)}` : ''}</div>
          </div>
          ${status[p.status] || ''}
        </div>`).join('')
    : '<p class="muted">Оплат парковки пока нет.</p>';
}

$('#parking-options').addEventListener('click', async (e) => {
  const hours = Number(e.target.dataset?.hours);
  if (!hours) return;
  const plate = $('#plate').value.trim();
  if (!plate) return toast('Введите госномер', true);
  const price = hours * tariff.price_per_hour;
  if (!confirm(`Оплатить парковку ${plate.toUpperCase()} на ${hours} ч за ${tenge(price)}?`)) return;
  e.target.disabled = true;
  try {
    const fresh = await api(`/api/student/${me.publicKey}`);
    const nonce = fresh.next_nonce;
    const signature = await sign(me, parkingMessage(hours, price, nonce, me.publicKey));
    const r = await api('/api/parking', {
      method: 'POST',
      body: { student: me.publicKey, plate, hours, price, nonce, signature },
    });
    try { localStorage.setItem('unicoin:plate', r.plate); } catch {}
    toast(`Парковка ${r.plate} оплачена до ${fmtClock(r.session?.end)}`);
    await refresh();
  } catch (ex) {
    toast(ex.message, true);
  } finally {
    e.target.disabled = false;
  }
});

// ---------- транскрипт ----------

/// Телефон подписывает запрос своим ключом: транскрипт видит только владелец.
async function loadTranscript() {
  if (!me || !data || data.status !== 'registered') return;
  const box = $('#transcript');
  try {
    const r = await api(`/api/student/${me.publicKey}/transcript`, { headers: await ownerHeaders() });
    transcript = r.transcript;
    box.innerHTML = renderTranscript(r.transcript);
    $('#transcript-qr-svg').innerHTML = r.qr_svg;
    $('#transcript-url').textContent = r.verify_url;
    transcriptLoaded = true;
  } catch (e) {
    box.innerHTML = `<p class="notice err">${esc(e.message)}</p>`;
  }
}

$('#transcript-refresh').addEventListener('click', loadTranscript);
$('#transcript-share').addEventListener('click', async () => {
  await loadTranscript();
  $('#transcript-qr').classList.toggle('hidden');
});
$('#transcript-copy').addEventListener('click', () => shareLink('Транскрипт UniCoin', $('#transcript-url').textContent));

$('#forget').addEventListener('click', async (e) => {
  e.preventDefault();
  if (!confirm('Удалить ключ из этого браузера? Чтобы вернуть счёт и оценки, зарегистрируйтесь заново с тем же номером студенческого и попросите перенести данные.')) return;
  await forgetIdentity();
  location.href = '/';
});

// ---------- старт ----------

const openTab = setupTabs((tab) => {
  if (tab === 'study') loadTranscript();
  // Ректорат мог развернуть новый контракт или версию, пока страница открыта.
  if (tab === 'requests' || tab === 'home') loadContracts();
});
(async () => {
  try {
    info = await api('/api/info');
    shop = info.shop;
    tariff = info.parking;
  } catch (e) {
    toast(e.message, true);
  }
  me = await loadIdentity();
  if (!me) {
    show('view-register');
    renderCheckin();
    return;
  }
  await loadContracts();
  await refresh();
  if (payTo && data?.status === 'registered') openTransfer(payTo, payName);
})();
