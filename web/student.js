// Телефон студента: регистрация, отметка по QR, баланс, оценки и магазин.

import { api, $, esc, short, fmtTime, signed, toast, setupTabs } from '/static/common.js';
import { loadIdentity, createIdentity, forgetIdentity, sign, checkinMessage, purchaseMessage } from '/static/crypto.js';

const params = new URLSearchParams(location.search);
const lesson = params.get('lesson');
const code = params.get('code');

let me = null;        // ключ из IndexedDB
let data = null;      // последний ответ /api/student/{key}
let shop = [];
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
    data = await api(`/api/student/${me.publicKey}`);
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
      show('view-waiting');
      $('#waiting-key').textContent = short(me.publicKey);
      $('#waiting-text').textContent = data.status === 'approving'
        ? 'Регистрация подтверждена и попадёт в блок через несколько секунд.'
        : 'Преподаватель должен подтвердить регистрацию в панели. Страница обновится сама.';
      poll(2000);
      break;
    default:
      show('view-main');
      renderMain();
      poll(3000);
  }
  renderCheckin();
}

// ---------- регистрация ----------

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
      body: { public_key: me.publicKey, name: $('#reg-name').value, student_id: $('#reg-id').value },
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
    const signature = await sign(me, checkinMessage(lesson, code, me.publicKey));
    const r = await api('/api/checkin', {
      method: 'POST',
      body: { lesson_id: lesson, code, student: me.publicKey, signature },
    });
    result.className = 'notice ok';
    result.textContent = `Вы отмечены: ${r.subject}. 2 монеты начислятся, когда преподаватель закроет пару.`;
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

function renderMain() {
  $('#my-key').textContent = short(me.publicKey);
  $('#balance').textContent = data.balance;
  $('#pending-balance').textContent = data.pending_balance !== data.balance
    ? `С учётом операций, которые ещё не попали в блок: ${data.pending_balance}`
    : '';

  $('#history').innerHTML = data.history.length
    ? data.history.map((h) => `
        <div class="list-item">
          <div class="spacer">
            <div>${esc(h.description)}</div>
            <div class="small muted">${h.pending ? '<span class="badge warn">ждёт блока</span>' : `${fmtTime(h.time)} · блок #${h.block}`}</div>
          </div>
          ${signed(h.amount)}
        </div>`).join('')
    : '<p class="muted">Пока ничего нет. Монеты начисляются за пары и оценки.</p>';

  const cell = (v) => (v === null || v === undefined ? '<span class="muted">—</span>' : v);
  $('#grades').innerHTML = `
    <tr><th>Предмет</th><th>Атт 1</th><th>Атт 2</th><th>Финал</th><th>Всего</th></tr>
    ${data.grades.map((g) => `<tr><td>${esc(g.name)}</td><td>${cell(g.att1)}</td><td>${cell(g.att2)}</td><td>${cell(g.final)}</td><td><b>${g.total}</b></td></tr>`).join('')}`;
  $('#attendance').innerHTML = `
    <tr><th>Предмет</th><th>Атт 1</th><th>Атт 2</th><th>Финал</th></tr>
    ${data.attendance.map((a) => `<tr><td>${esc(a.name)}${a.manual ? ` <span class="small muted">(вручную: ${a.manual})</span>` : ''}</td><td>${a.att1}</td><td>${a.att2}</td><td>${a.final}</td></tr>`).join('')}`;

  renderShop();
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

function renderShop() {
  const available = data.pending_balance;
  $('#shop').innerHTML = shop.map((item) => `
    <div class="item">
      <div>${esc(item.name)}</div>
      <div class="price">${item.price}</div>
      ${available < item.price ? `<div class="small muted">не хватает ${item.price - available}</div>` : ''}
      <button class="small${available < item.price ? ' secondary' : ''}" data-buy="${esc(item.id)}">Купить</button>
    </div>`).join('');
}

$('#shop').addEventListener('click', async (e) => {
  const id = e.target.dataset?.buy;
  if (!id) return;
  const item = shop.find((i) => i.id === id);
  if (!confirm(`Купить «${item.name}» за ${item.price} монет?`)) return;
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

$('#forget').addEventListener('click', async (e) => {
  e.preventDefault();
  if (!confirm('Удалить ключ из этого браузера? Монеты на нём станут недоступны: перенос баланса в демо не предусмотрен.')) return;
  await forgetIdentity();
  location.href = '/';
});

// ---------- старт ----------

setupTabs();
(async () => {
  try { shop = await api('/api/shop'); } catch {}
  me = await loadIdentity();
  if (!me) {
    show('view-register');
    renderCheckin();
    return;
  }
  await refresh();
})();
