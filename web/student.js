// Телефон студента: регистрация, отметка по QR, баланс, оценки и магазин.

import {
  api, $, esc, short, fmtTime, fmtClock, fmtLeft, signed, toast, setupTabs, renderTranscript, sha256File, onTimeBadge,
} from '/static/common.js';
import {
  loadIdentity, createIdentity, forgetIdentity, sign,
  checkinMessage, purchaseMessage, parkingMessage, transcriptAccessMessage, submissionMessage,
} from '/static/crypto.js';

const params = new URLSearchParams(location.search);
const lesson = params.get('lesson');
const code = params.get('code');
// У пары включена геозона: перед отметкой нужна геопозиция телефона.
const needGeo = params.get('geo') === '1';

// Установка как приложение (PWA). Без service worker страница тоже работает.
if ('serviceWorker' in navigator) {
  navigator.serviceWorker.register('/sw.js').catch(() => {});
}

let me = null;        // ключ из IndexedDB
let data = null;      // последний ответ /api/student/{key}
let shop = [];
let tariff = null;    // тариф парковки из /api/info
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
    case 'migrated':
      show('view-waiting');
      $('#waiting-key').textContent = short(me.publicKey);
      $('#waiting-text').textContent = {
        approving: 'Регистрация подтверждена и попадёт в блок через несколько секунд.',
        migrated: 'Баланс, оценки и бейджи перенесены на ваш новый телефон. Этот ключ больше не используется.',
      }[data.status] || 'Преподаватель должен подтвердить регистрацию в панели. Страница обновится сама.';
      if (data.status !== 'migrated') poll(2000);
      break;
    default:
      show('view-main');
      renderMain();
      // Открыли сразу на вкладке «Учёба» — транскрипт ещё не загружен.
      if (!transcriptLoaded && !$('section[data-tab=grades]').classList.contains('hidden')) loadTranscript();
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
    let location = null;
    if (needGeo) {
      result.className = 'notice';
      result.textContent = 'Определяю геопозицию…';
      location = await phonePosition();
    }
    const signature = await sign(me, checkinMessage(lesson, code, me.publicKey));
    const r = await api('/api/checkin', {
      method: 'POST',
      body: { lesson_id: lesson, code, student: me.publicKey, signature, location },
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

function phonePosition() {
  return new Promise((resolve, reject) => {
    if (!navigator.geolocation) return reject(new Error('Телефон не умеет определять геопозицию'));
    navigator.geolocation.getCurrentPosition(
      (p) => resolve({ lat: p.coords.latitude, lon: p.coords.longitude, accuracy: p.coords.accuracy }),
      () => reject(new Error('На этой паре нужна геопозиция: разрешите браузеру доступ к ней и нажмите «Отметиться» ещё раз')),
      { enableHighAccuracy: true, timeout: 15000, maximumAge: 30000 },
    );
  });
}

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
  renderParking();
  renderBadges();
  renderAssignments();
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
  const remaining = data.remaining || {};
  $('#shop').innerHTML = shop.map((item) => {
    const left = remaining[item.id];
    const soldOut = left === 0;
    return `
    <div class="item">
      <div>${esc(item.name)}</div>
      <div class="price">${item.price}</div>
      ${left != null ? `<div class="small ${soldOut ? 'minus' : 'muted'}">${soldOut ? 'закончился' : `осталось ${left}`}</div>` : ''}
      ${!soldOut && available < item.price ? `<div class="small muted">не хватает ${item.price - available}</div>` : ''}
      <button class="small${soldOut || available < item.price ? ' secondary' : ''}" data-buy="${esc(item.id)}" ${soldOut ? 'disabled' : ''}>Купить</button>
    </div>`;
  }).join('');
}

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

// ---------- парковка ----------

try { $('#plate').value = localStorage.getItem('unicoin:plate') || ''; } catch {}

function renderParking() {
  if (!tariff) return;
  const available = data.pending_balance;
  $('#parking-tariff').textContent = `${tariff.price_per_hour} монет за час. Доступно: ${available} монет.`;
  $('#parking-options').innerHTML = tariff.hours.map((h) => {
    const price = h * tariff.price_per_hour;
    return `<button class="${available < price ? 'secondary' : ''}" data-hours="${h}">${h} ч — ${price}</button>`;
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
            <b class="mono" style="font-size:16px">${esc(p.plate || '—')}</b> · ${p.hours} ч · ${p.price} монет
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
  if (!confirm(`Оплатить парковку ${plate.toUpperCase()} на ${hours} ч за ${price} монет?`)) return;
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
    const ts = Math.floor(Date.now() / 1000);
    const signature = await sign(me, transcriptAccessMessage(me.publicKey, ts));
    const r = await api(`/api/student/${me.publicKey}/transcript`, {
      headers: { 'x-unicoin-auth': `${ts}.${signature}` },
    });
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
$('#transcript-copy').addEventListener('click', async () => {
  const url = $('#transcript-url').textContent;
  try {
    if (navigator.share) await navigator.share({ title: 'Транскрипт UniCoin', url });
    else { await navigator.clipboard.writeText(url); toast('Ссылка скопирована'); }
  } catch {}
});

$('#forget').addEventListener('click', async (e) => {
  e.preventDefault();
  if (!confirm('Удалить ключ из этого браузера? Монеты на нём станут недоступны: перенос баланса в демо не предусмотрен.')) return;
  await forgetIdentity();
  location.href = '/';
});

// ---------- старт ----------

setupTabs((tab) => { if (tab === 'grades') loadTranscript(); });
(async () => {
  try {
    const info = await api('/api/info');
    shop = info.shop;
    tariff = info.parking;
  } catch {}
  me = await loadIdentity();
  if (!me) {
    show('view-register');
    renderCheckin();
    return;
  }
  await refresh();
})();
