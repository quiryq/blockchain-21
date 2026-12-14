// Кабинеты сотрудников: вход, вкладки по ролям и учебная часть — студенты
// и профили, пара с QR, оценки, задания, исправления, заказы, парковка.
// Входящие, деньги, зарплата, контракты и выборы — в cabinet.js.

import {
  api, $, esc, short, fmtTime, fmtClock, fmtLeft, tenge, toast, setupTabs, renderTranscript, sha256File, onTimeBadge,
  getPosition, setCabinet,
} from '/static/common.js';
import { mountExplorer } from '/static/explorer.js';
import { renderStats } from '/static/stats.js';
import { cabinetTabs } from '/static/cabinet.js';

let me = null;
let info = null;
let students = [];
let currentLesson = null;
const timers = {};

const nameOf = (key) => students.find((s) => s.key === key)?.name || short(key);
const registered = () => students.filter((s) => s.status === 'registered' || s.status === 'approving');

function every(name, fn, ms) {
  clearInterval(timers[name]);
  fn();
  timers[name] = setInterval(fn, ms);
}

/// Выполняет запрос и показывает итог. После перезапуска узла сессия
/// кончается: тогда возвращаемся к форме входа.
async function action(promise, okMessage) {
  try {
    const r = await promise;
    if (okMessage) toast(okMessage);
    return r;
  } catch (e) {
    toast(e.message, true);
    if (e.status === 401) setTimeout(() => location.reload(), 1500);
    return null;
  }
}

// ---------- студенты ----------

const statusText = {
  requested: '<span class="badge warn">ждёт подтверждения</span>',
  approving: '<span class="badge">подтверждён, ждёт блока</span>',
  registered: '<span class="badge ok">зарегистрирован</span>',
  unknown: '<span class="badge">неизвестен</span>',
};

async function loadStudents() {
  students = await api('/api/admin/students');
}

async function renderStudents() {
  await loadStudents();
  $('#students').innerHTML = students.length
    ? `<tr><th>Имя</th><th>Студенческий</th><th>Ключ</th><th>Статус</th><th>Баланс</th><th></th></tr>
       ${students.map((s) => `<tr>
         <td>${esc(s.name || '—')}</td><td>${esc(s.student_id || '')}</td>
         <td class="mono">${short(s.key)}</td><td>${statusText[s.status] || ''}</td><td>${tenge(s.balance)}</td>
         <td>${s.status === 'requested' && s.migrate_from ? `<button class="small" data-migrate="${s.key}" data-old="${s.migrate_from.key}" title="Номер студенческого совпадает с уже зарегистрированным студентом">Перенести с прошлого телефона (${esc(s.migrate_from.name)})</button> ` : ''}
             ${s.status === 'requested' ? `<button class="small${s.migrate_from ? ' secondary' : ''}" data-approve="${s.key}">${s.migrate_from ? 'Новый студент' : 'Подтвердить'}</button>` : ''}
             ${s.status !== 'requested' && s.name ? `<button class="small secondary" data-profile="${s.key}">Профиль и транскрипт</button>` : ''}</td>
       </tr>`).join('')}`
    : '<tr><td class="muted">Заявок пока нет.</td></tr>';
}

// ---------- профиль студента: ЕНТ, группа, прошлые семестры ----------

let profileKey = null;

async function openProfile(key) {
  profileKey = key;
  const card = $('#profile-card');
  card.classList.remove('hidden');
  try {
    const r = await api(`/api/admin/students/${key}/profile`);
    $('#profile-title').textContent = `${r.profile.name} · ${r.profile.student_id}`;
    $('#profile-group').value = r.profile.group || '';
    $('#profile-ent').value = r.profile.ent ?? '';
    $('#profile-past').value = r.profile.past_csv || '';
    renderProfileTranscript(r);
    card.scrollIntoView({ behavior: 'smooth' });
  } catch (e) {
    toast(e.message, true);
  }
}

function renderProfileTranscript(r) {
  $('#profile-transcript').innerHTML = `
    ${renderTranscript(r.transcript)}
    <div class="row" style="align-items:flex-start; margin-top:12px">
      <div class="reg-qr">${r.qr_svg}</div>
      <div class="spacer"><p class="small muted">Ссылка для проверки транскрипта (её же студент видит у себя в телефоне):</p>
        <p class="mono small"><a href="${esc(r.verify_url)}" target="_blank">${esc(r.verify_url)}</a></p></div>
    </div>`;
}

$('#profile-close').addEventListener('click', () => {
  profileKey = null;
  $('#profile-card').classList.add('hidden');
});

$('#profile-save').addEventListener('click', async () => {
  const entText = $('#profile-ent').value.trim();
  const body = {
    group: $('#profile-group').value,
    ent: entText === '' ? null : Number(entText),
    past_csv: $('#profile-past').value,
  };
  const r = await action(api(`/api/admin/students/${profileKey}/profile`, { method: 'POST', body }));
  if (!r) return;
  toast(r.tx_id ? 'Профиль сохранён, хеш отправлен в блокчейн' : 'Профиль сохранён, хеш не изменился');
  // Через блок статус сменится на «подтверждён блоком #N».
  setTimeout(() => profileKey && openProfile(profileKey), 6000);
  openProfile(profileKey);
});

$('#students').addEventListener('click', async (e) => {
  if (e.target.dataset?.profile) return openProfile(e.target.dataset.profile);
  if (e.target.dataset?.migrate) {
    const { migrate, old } = e.target.dataset;
    if (!confirm('Перенести счёт, оценки и бейджи на новый телефон? Старый телефон после этого работать не будет.')) return;
    e.target.disabled = true;
    await action(api(`/api/admin/students/${migrate}/migrate`, { method: 'POST', body: { old } }), 'Перенос отправлен в сеть');
    return renderStudents();
  }
  const key = e.target.dataset?.approve;
  if (!key) return;
  e.target.disabled = true;
  await action(api(`/api/admin/students/${key}/approve`, { method: 'POST' }), 'Регистрация отправлена в сеть');
  renderStudents();
});

async function renderRegisterLink() {
  const r = await api('/api/admin/register-link');
  document.querySelectorAll('[data-register-qr]').forEach((el) => { el.innerHTML = r.qr_svg; });
  document.querySelectorAll('[data-register-url]').forEach((el) => { el.textContent = r.url; });
  if (r.url.startsWith('http://') && !/\/\/(localhost|127\.0\.0\.1)/.test(r.url)) {
    document.querySelectorAll('[data-register-url]').forEach((el) => el.insertAdjacentHTML('afterend', '<div class="notice warn small">Адрес не HTTPS: на телефоне браузер не даст создать ключ. Запустите узел с туннелем (demo\\unicoin.ps1) или задайте public_url.</div>'));
  }
}

// ---------- пара ----------

async function renderLessonStart() {
  const open = await api('/api/admin/lessons');
  $('#open-lessons').innerHTML = open.length
    ? `<p class="muted small">Открытые пары:</p>${open.map((l) => `<div class="list-item"><span class="spacer">${esc(l.subject_name)} · начата ${fmtTime(l.opened_at)} · отметок: ${l.count}</span><button class="small secondary" data-open="${l.id}">Открыть</button></div>`).join('')}`
    : '';
}

$('#open-lessons').addEventListener('click', (e) => {
  if (e.target.dataset?.open) openLesson(e.target.dataset.open);
});

$('#lesson-start-btn').addEventListener('click', async () => {
  const radius = Number($('#lesson-geo').value);
  let geofence = null;
  if (radius) {
    try {
      // Центр зоны — координаты этого ноутбука.
      geofence = { center: await getPosition(), radius };
    } catch (e) {
      return toast(`Геопозиция ноутбука: ${e.message}`, true);
    }
  }
  const r = await action(api('/api/admin/lessons', { method: 'POST', body: { subject: $('#lesson-subject').value, geofence } }));
  if (r) openLesson(r.id);
});

function openLesson(id) {
  currentLesson = id;
  $('#lesson-start').classList.add('hidden');
  $('#lesson-active').classList.remove('hidden');
  every('lesson', refreshLesson, 1000);
}

function closeLessonView() {
  clearInterval(timers.lesson);
  currentLesson = null;
  $('#lesson-active').classList.add('hidden');
  $('#lesson-start').classList.remove('hidden');
  renderLessonStart();
}

let shownCode = null;
async function refreshLesson() {
  const id = currentLesson;
  if (!id) return;
  let l;
  try {
    l = await api(`/api/admin/lessons/${id}`);
  } catch (e) {
    // Пару уже закрыли, пока шёл запрос: это не ошибка.
    if (currentLesson !== id) return;
    toast(e.message, true);
    return closeLessonView();
  }
  if (currentLesson !== id) return;
  if (l.code !== shownCode) {
    $('#qr').innerHTML = l.qr_svg;
    $('#qr-code').textContent = l.code;
    $('#qr-url').textContent = l.url;
    shownCode = l.code;
  }
  $('#qr-timer').textContent = `код сменится через ${l.seconds_left} с`;
  $('#lesson-title').textContent = `${l.subject_name} · ${l.date} · отметились: ${l.checkins.length}`
    + (l.geofence ? ` · геозона ${l.geofence.radius} м` : '');
  $('#checkins').innerHTML = l.checkins.length
    ? l.checkins.map((c) => `<div class="list-item">
        <span class="spacer">${esc(c.name || short(c.student))}
          ${c.manual ? '<span class="badge warn">вручную, без подписи студента</span>' : '<span class="badge ok">подпись студента</span>'}
          ${c.distance != null ? `<span class="badge" title="Расстояние до ноутбука">${c.distance} м</span>` : ''}
          <span class="small muted">${fmtTime(c.at)}</span></span>
        <button class="small secondary" data-remove="${c.student}" title="Убрать из списка">Убрать</button>
      </div>`).join('')
    : '<p class="muted">Пока никто не отметился.</p>';
  const inList = new Set(l.checkins.map((c) => c.student));
  const options = registered().filter((s) => !inList.has(s.key));
  const select = $('#manual-student');
  const keep = select.value;
  select.innerHTML = options.map((s) => `<option value="${s.key}">${esc(s.name || short(s.key))}</option>`).join('');
  if (options.some((s) => s.key === keep)) select.value = keep;
}

$('#checkins').addEventListener('click', async (e) => {
  const student = e.target.dataset?.remove;
  if (!student) return;
  await action(api(`/api/admin/lessons/${currentLesson}/remove`, { method: 'POST', body: { student } }));
  refreshLesson();
});

$('#manual-add').addEventListener('click', async () => {
  const student = $('#manual-student').value;
  if (!student) return;
  await action(api(`/api/admin/lessons/${currentLesson}/add`, { method: 'POST', body: { student } }));
  refreshLesson();
});

$('#lesson-close').addEventListener('click', async () => {
  if (!confirm('Закрыть пару и отправить посещаемость в блокчейн?')) return;
  // Сначала останавливаем опрос пары: иначе запрос, ушедший сразу после
  // закрытия, получит «пара не найдена» и покажет ложную ошибку.
  const id = currentLesson;
  clearInterval(timers.lesson);
  currentLesson = null;
  const btn = $('#lesson-close');
  btn.disabled = true;
  const r = await action(api(`/api/admin/lessons/${id}/close`, { method: 'POST' }));
  btn.disabled = false;
  if (!r) return openLesson(id);
  toast(r.count ? `Пара закрыта, отметок: ${r.count}. Каждому ${tenge(2 * info.tenge_per_point)}, когда транзакция попадёт в блок` : 'Пара закрыта без отметок');
  if (document.fullscreenElement) document.exitFullscreen();
  closeLessonView();
});

$('#fullscreen').addEventListener('click', () => $('#qr-box').requestFullscreen?.());

// ---------- оценки ----------

/// Буквенная оценка по шкале РК (та же, что в src/transcript.rs).
function letterOf(points) {
  const scale = [[95, 'A'], [90, 'A−'], [85, 'B+'], [80, 'B'], [75, 'B−'], [70, 'C+'], [65, 'C'], [60, 'C−'], [55, 'D+'], [50, 'D'], [25, 'FX']];
  return (scale.find(([min]) => points >= min) || [0, 'F'])[1];
}

let shownGrades = '';
/// Фоновое обновление не трогает таблицу, пока в ней набирают баллы.
async function pollGrades() {
  const typing = [...document.querySelectorAll('#grades input')].some((i) => i.value || i === document.activeElement);
  if (!typing) await renderGrades();
}

async function renderGrades() {
  await loadStudents();
  const subject = $('#grades-subject').value;
  const data = await api('/api/admin/grades');
  const teacher = me.roles.includes('teacher');
  const rows = registered().map((s) => {
    const g = data.students.find((x) => x.key === s.key)?.grades || [];
    const cells = info.parts.map((p) => {
      const cur = g.find((x) => x.subject === subject && x.part === p.id);
      const value = cur
        ? `<b>${cur.points}</b>${cur.pending ? ' <span class="badge warn">ждёт блока</span>' : teacher ? ` <button class="small secondary" data-fix="${s.key}|${p.id}|${cur.points}" title="Нужна вторая подпись офиса регистратора">Исправить</button>` : ''}`
        : '<span class="muted">—</span>';
      if (!teacher) return `<td>${value}</td>`;
      return `<td><div class="row">${value}<span class="spacer"></span>
        <input class="points" type="number" min="0" step="1" placeholder="0–${p.max}" data-student="${s.key}" data-part="${p.id}">
        <button class="small secondary" data-grade="${s.key}|${p.id}">Поставить</button></div></td>`;
    }).join('');
    const mine = g.filter((x) => x.subject === subject);
    const total = mine.reduce((sum, x) => sum + x.points, 0);
    const done = mine.length === info.parts.length;
    const totalCell = mine.length ? `<b>${total}</b>${done ? ` · ${letterOf(total)}` : ''}` : '<span class="muted">—</span>';
    return `<tr><td>${esc(s.name || short(s.key))}</td>${cells}<td>${totalCell}</td></tr>`;
  });
  const html = rows.length
    ? `<tr><th>Студент</th>${info.parts.map((p) => `<th>${esc(p.label)} (0–${p.max})</th>`).join('')}<th>Итого</th></tr>${rows.join('')}`
    : '<tr><td class="muted">Зарегистрированных студентов пока нет.</td></tr>';
  if (html === shownGrades) return;
  shownGrades = html;
  $('#grades').innerHTML = html;
}

$('#grades').addEventListener('click', async (e) => {
  if (e.target.dataset?.fix) {
    const [student, part, old] = e.target.dataset.fix.split('|');
    const label = info.parts.find((p) => p.id === part).label;
    const value = prompt(`${label}: сейчас ${old}. Новая оценка:`);
    if (value === null) return;
    const reason = prompt('Причина исправления (её увидят в блокчейне):', 'апелляция');
    if (!reason) return;
    const r = await action(
      api('/api/admin/corrections', {
        method: 'POST',
        body: { student, subject: $('#grades-subject').value, part, new_points: Number(value), reason },
      }),
      'Исправление подписано и ждёт офис регистратора',
    );
    if (r) renderGrades();
    return;
  }
  const ref = e.target.dataset?.grade;
  if (!ref) return;
  const [student, part] = ref.split('|');
  const input = document.querySelector(`input[data-student="${student}"][data-part="${part}"]`);
  const points = Number(input.value);
  if (input.value === '' || !Number.isInteger(points) || points < 0) return toast('Введите целое число баллов', true);
  const label = info.parts.find((p) => p.id === part).label;
  const r = await action(
    api('/api/admin/grades', { method: 'POST', body: { student, subject: $('#grades-subject').value, part, points } }),
    `${label}: ${points} — отправлено в сеть`,
  );
  if (r) input.value = '';
  renderGrades();
});

$('#grades-subject').addEventListener('change', renderGrades);

// ---------- заказы ----------

async function renderOrders() {
  const orders = await api('/api/admin/orders');
  const status = { pending: '<span class="badge warn">ждёт блока</span>', paid: '<span class="badge">оплачен</span>', issued: '<span class="badge ok">выдан</span>' };
  $('#orders').innerHTML = orders.length
    ? `<tr><th>Код</th><th>Студент</th><th>Товар</th><th>Цена</th><th>Время</th><th>Статус</th><th></th></tr>
       ${orders.map((o) => `<tr>
         <td class="mono"><b>${esc(o.code)}</b></td><td>${esc(o.name || short(o.student))}</td>
         <td>${esc(o.item_name)}</td><td>${tenge(o.price)}</td><td class="small">${fmtTime(o.time)}</td><td>${status[o.status]}</td>
         <td>${o.status === 'paid' ? `<button class="small" data-issue="${o.id}">Выдано</button>` : ''}</td>
       </tr>`).join('')}`
    : '<tr><td class="muted">Заказов пока нет.</td></tr>';
}

$('#orders').addEventListener('click', async (e) => {
  const id = e.target.dataset?.issue;
  if (!id) return;
  await action(api(`/api/admin/orders/${id}/issued`, { method: 'POST' }), 'Отмечено как выданное');
  renderOrders();
});

// ---------- парковка ----------

const parkingStatus = {
  pending: '<span class="badge warn">ждёт блока</span>',
  active: '<span class="badge ok">оплачено</span>',
  upcoming: '<span class="badge">оплачено, начнётся позже</span>',
  expired: '<span class="badge">время вышло</span>',
};

async function renderParking() {
  const r = await api('/api/admin/parking');
  $('#parking').innerHTML = r.sessions.length
    ? `<tr><th>Госномер</th><th>Кто оплатил</th><th>Часы</th><th>Оплачено</th><th>Время</th><th>Статус</th></tr>
       ${r.sessions.map((p) => `<tr>
         <td class="mono"><b>${esc(p.plate || '— (другой узел)')}</b></td><td>${esc(p.name || short(p.student))}</td>
         <td>${p.hours}</td><td>${tenge(p.price)}</td>
         <td class="small">${fmtClock(p.start)}–${fmtClock(p.end)}${p.status === 'active' ? ` · ещё ${fmtLeft(p.end, r.now)}` : ''}</td>
         <td>${parkingStatus[p.status] || ''}</td>
       </tr>`).join('')}`
    : '<tr><td class="muted">Оплат парковки пока нет.</td></tr>';
}

$('#plate-form').addEventListener('submit', async (e) => {
  e.preventDefault();
  const box = $('#plate-result');
  try {
    const r = await api(`/api/admin/parking?plate=${encodeURIComponent($('#plate-check').value)}`);
    const live = r.sessions.filter((p) => p.status !== 'expired');
    const until = Math.max(0, ...live.map((p) => p.end));
    box.innerHTML = live.length
      ? `<div class="notice ok"><b>${esc(r.plate)}</b>: парковка оплачена до ${fmtClock(until)} (ещё ${fmtLeft(until, r.now)}), на имя ${esc(live[0].name || short(live[0].student))}.</div>`
      : `<div class="notice err"><b>${esc(r.plate)}</b>: оплаченной парковки сейчас нет.</div>`;
  } catch (ex) {
    box.innerHTML = `<div class="notice err">${esc(ex.message)}</div>`;
  }
});

// ---------- задания ----------

async function renderAssignments() {
  const list = await api('/api/admin/assignments');
  const select = $('#check-assignment');
  const keep = select.value;
  select.innerHTML = list.length
    ? list.map((a) => `<option value="${a.id}">${esc(a.subject_name)} · ${esc(a.title)}</option>`).join('')
    : '<option value="">Заданий пока нет</option>';
  if (list.some((a) => a.id === keep)) select.value = keep;
  $('#assignments').innerHTML = list.length
    ? list.map((a) => `
      <div class="card">
        <div class="row"><h2 class="spacer" style="margin:0">${esc(a.title)}</h2><span class="badge">${esc(a.subject_name)}</span></div>
        <p class="small muted">Дедлайн: ${fmtTime(a.deadline)}${a.pending ? ' · <span class="badge warn">ждёт блока</span>' : ''} · сдач: ${a.submissions.length}</p>
        ${a.submissions.length ? `<div class="table-wrap"><table>
          <tr><th>Студент</th><th>SHA-256 файла</th><th>Время блока</th><th>Статус</th></tr>
          ${a.submissions.map((x) => `<tr><td>${esc(x.name)}</td><td class="mono">${x.file_hash.slice(0, 16)}…</td>
            <td class="small">${x.time ? `${fmtTime(x.time)} · блок #${x.block}` : '—'}</td><td>${onTimeBadge(x.on_time)}</td></tr>`).join('')}
        </table></div>` : '<p class="muted">Пока никто не сдал.</p>'}
      </div>`).join('')
    : '<div class="card muted">Заданий пока нет.</div>';
}

$('#assignment-form').addEventListener('submit', async (e) => {
  e.preventDefault();
  const deadline = Math.floor(new Date($('#assignment-deadline').value).getTime() / 1000);
  if (!deadline) return toast('Укажите дедлайн', true);
  const r = await action(
    api('/api/admin/assignments', {
      method: 'POST',
      body: { subject: $('#assignment-subject').value, title: $('#assignment-title').value, deadline },
    }),
    'Задание отправлено в сеть',
  );
  if (r) { $('#assignment-title').value = ''; renderAssignments(); }
});

$('#check-file').addEventListener('change', async (e) => {
  const file = e.target.files[0];
  const box = $('#check-result');
  if (!file || !$('#check-assignment').value) return;
  try {
    const file_hash = await sha256File(file);
    const r = await api('/api/admin/assignments/check', {
      method: 'POST',
      body: { assignment: $('#check-assignment').value, file_hash },
    });
    box.innerHTML = r.matches.length
      ? r.matches.map((m) => `<div class="notice ${m.on_time === false ? 'warn' : 'ok'}"><b>${esc(file.name)}</b> сдал(а) ${esc(m.name)}
          ${m.time ? `${fmtTime(m.time)} (блок #${m.block})` : '— ждёт блока'} · ${m.on_time == null ? '' : m.on_time ? 'до дедлайна' : 'после дедлайна'}.
          Файл не изменён: хеш совпадает с записью в блокчейне.</div>`).join('')
      : `<div class="notice err"><b>${esc(file.name)}</b>: такого файла по заданию «${esc(r.title)}» в блокчейне нет — его не сдавали или изменили после сдачи.</div>`;
  } catch (ex) {
    box.innerHTML = `<div class="notice err">${esc(ex.message)}</div>`;
  }
  e.target.value = '';
});

// ---------- исправления оценок ----------

async function renderCorrections() {
  const r = await api('/api/admin/corrections');
  $('#correction-requests').innerHTML = r.requests.length
    ? `<tr><th>Студент</th><th>Оценка</th><th>Было → стало</th><th>Причина</th><th>Предложил</th><th></th></tr>
       ${r.requests.map((x) => `<tr><td>${esc(x.name)}</td><td>${esc(x.subject)} · ${esc(x.part)}</td>
         <td><b>${x.old_points} → ${x.new_points}</b></td><td>${esc(x.reason)}</td><td class="small">${esc(x.teacher)}<br>${fmtTime(x.created_at)}</td>
         <td>${r.can_approve ? `<button class="small" data-approve-fix="${x.id}">Подписать</button>
             <button class="small secondary" data-reject-fix="${x.id}">Отклонить</button>` : '<span class="small muted">ждёт офис регистратора</span>'}</td></tr>`).join('')}`
    : '<tr><td class="muted">Заявок нет. Преподаватель создаёт их кнопкой «Исправить» на вкладке «Оценки».</td></tr>';
  $('#correction-history').innerHTML = r.history.length
    ? `<tr><th>Студент</th><th>Оценка</th><th>Было → стало</th><th>Причина</th><th>Подписи</th><th>Блок</th></tr>
       ${r.history.map((x) => `<tr><td>${esc(x.name)}</td><td>${esc(x.subject)} · ${esc(x.part)}</td>
         <td><b>${x.old_points} → ${x.new_points}</b></td><td>${esc(x.reason)}</td>
         <td class="small">${esc(x.teacher)} + ${esc(x.dean)}</td>
         <td class="small">${x.block != null ? `#${x.block}` : '<span class="badge warn">ждёт блока</span>'}</td></tr>`).join('')}`
    : '<tr><td class="muted">Исправлений пока не было.</td></tr>';
}

$('#correction-requests').addEventListener('click', async (e) => {
  const approve = e.target.dataset?.approveFix;
  const reject = e.target.dataset?.rejectFix;
  if (approve) await action(api(`/api/admin/corrections/${approve}/approve`, { method: 'POST' }), 'Одобрено: исправление с двумя подписями отправлено в сеть');
  if (reject) await action(api(`/api/admin/corrections/${reject}/reject`, { method: 'POST' }), 'Заявка отклонена');
  if (approve || reject) renderCorrections();
});

// ---------- вход и вкладки ----------

const ROLE_TABS = {
  teacher: ['inbox', 'lesson', 'grades', 'assignments', 'students', 'corrections', 'stats'],
  dean: ['inbox', 'students', 'grades', 'corrections', 'stats'],
  rector: ['inbox', 'memos', 'contracts', 'money', 'stats'],
  accountant: ['payroll', 'employees', 'inbox'],
  issuer: ['money'],
  merchant: ['orders', 'parking', 'money'],
  dorm: ['inbox'],
  library: ['inbox'],
  military: ['inbox'],
  election: ['elections'],
};

const RENDER = {
  grades: [pollGrades, 3000],
  students: [renderStudents, 3000],
  orders: [renderOrders, 3000],
  parking: [renderParking, 5000],
  assignments: [renderAssignments, 4000],
  corrections: [renderCorrections, 4000],
  stats: [() => renderStats($('#stats')), 10000],
};

let explorerMounted = false;
function onTab(name) {
  Object.keys(RENDER).forEach((t) => clearInterval(timers[t]));
  if (RENDER[name]) every(name, () => RENDER[name][0]().catch((e) => toast(e.message, true)), RENDER[name][1]);
  if (name === 'lesson' && !currentLesson) renderLessonStart();
  if (name === 'explorer' && !explorerMounted) {
    explorerMounted = true;
    const seesNames = me.roles.includes('teacher') || me.roles.includes('dean');
    mountExplorer($('#explorer'), {
      names: async () => {
        if (!seesNames) return {};
        await loadStudents();
        return Object.fromEntries(students.filter((s) => s.name).map((s) => [s.key, s.name]));
      },
    });
  }
}

function setupSubjects() {
  const teacher = me.roles.includes('teacher');
  // Пары — только по своим предметам. В оценках чужие предметы тоже видны:
  // так можно показать, что сеть отклоняет оценку не своего преподавателя.
  const option = (s) => `<option value="${esc(s.id)}">${esc(s.name)}</option>`;
  const mine = info.subjects.filter((s) => me.subjects.includes(s.id));
  const others = info.subjects.filter((s) => !me.subjects.includes(s.id));
  $('#lesson-subject').innerHTML = mine.map(option).join('');
  $('#assignment-subject').innerHTML = mine.map(option).join('');
  $('#assignment-form').closest('.card').classList.toggle('hidden', !teacher);
  $('#grades-subject').innerHTML = teacher
    ? mine.map(option).join('') + (others.length ? `<optgroup label="Чужие предметы (сеть отклонит)">${others.map(option).join('')}</optgroup>` : '')
    : info.subjects.map(option).join('');
  $('#my-subjects').textContent = `Ваши предметы: ${mine.map((s) => s.name).join(', ')}.`;
  $('#grades-note').textContent = teacher
    ? `Один балл = ${tenge(info.tenge_per_point)} из фонда университета. Атт 1 и Атт 2 — 0–30, финал — 0–40. Оценку ставят один раз; кнопка «Исправить» отправляет исправление на вторую подпись в офис регистратора.`
    : 'Оценки ставит преподаватель предмета. Здесь их можно посмотреть и выгрузить.';
}

async function enter(login) {
  setCabinet(login);
  me = await api('/api/admin/me');
  info = await api('/api/info');
  location.hash = login;
  document.title = `${me.title} · UniCoin`;
  $('#cabinet-title').textContent = me.title;
  $('#node-name').textContent = [...me.role_names.filter((r) => !me.title.includes(r)), `узел «${info.node}»`, `ключ ${short(me.key)}`].join(' · ');
  $('#other-cabinet').classList.remove('hidden');
  $('#login').classList.add('hidden');
  $('#workspace').classList.remove('hidden');
  $('#tabs').classList.remove('hidden');
  document.querySelectorAll('[data-export]').forEach((a) => { a.href = `${a.getAttribute('href').split('?')[0]}?cabinet=${login}`; });

  // Порядок вкладок — как в списке роли, обозреватель последним.
  const tabs = [...new Set(me.roles.flatMap((r) => ROLE_TABS[r] || []))];
  if (me.employee && !tabs.includes('money')) tabs.push('money');
  tabs.push('explorer');
  const nav = $('#tabs');
  nav.querySelectorAll('button').forEach((b) => b.classList.toggle('hidden', !tabs.includes(b.dataset.tab)));
  tabs.forEach((t) => nav.append(nav.querySelector(`[data-tab="${t}"]`)));

  if (me.subjects.length || me.roles.includes('dean')) {
    setupSubjects();
    await loadStudents();
  }
  renderRegisterLink();
  const cabinet = cabinetTabs({ me, action, every, timers });
  setupTabs((name) => { onTab(name); cabinet(name); }, `cabinet:${login}`);
}

/// Чем занимается кабинет: подпись под его названием на странице входа.
const ROLE_ABOUT = {
  teacher: 'Пары, оценки, задания, ответы на апелляции',
  dean: 'Регистрация студентов, вторая подпись, заявки',
  rector: 'Контракты, фонды, приказы, подпись зарплаты',
  accountant: 'Сотрудники и зарплатные ведомости',
  issuer: 'Выпускает и погашает цифровые тенге',
  merchant: 'Заказы, парковка, выручка',
  dorm: 'Заселение, выселение, залоги',
  library: 'Обходные листы, долги по книгам',
  military: 'Справки для военкомата, воинский учёт',
  election: 'Назначает выборы студенческого президента',
};

async function showLogin() {
  const r = await api('/api/cabinets');
  $('#node-name').textContent = `узел «${r.node}»`;
  if (r.remote_blocked) {
    $('#login-blocked').textContent = 'Кабинеты открываются только на компьютере университета. Через туннель узел виден всему интернету, поэтому вход отсюда закрыт.';
    $('#login-blocked').classList.remove('hidden');
    return;
  }
  const wanted = r.cabinets.find((c) => c.login === location.hash.slice(1));
  if (wanted?.open) return enter(wanted.login);
  $('#cabinets').innerHTML = r.cabinets.length
    ? r.cabinets.map((c) => `<button class="cabinet" data-login="${esc(c.login)}"><b>${esc(c.title)}</b>
        <span class="small muted">${esc(c.roles.map((x) => ROLE_ABOUT[x] || x).join('. '))}</span>${c.open ? '<span class="badge ok" style="justify-self:start">вход выполнен</span>' : ''}</button>`).join('')
    : '<p class="muted">На этом узле кабинетов нет: они описаны в node.toml другого узла.</p>';
  const ask = (c) => {
    if (c.open) return enter(c.login).catch((e) => toast(e.message, true));
    $('#login-title').textContent = c.title;
    $('#login-form').dataset.login = c.login;
    $('#login-form').classList.remove('hidden');
    $('#login-password').value = '';
    $('#login-password').focus();
  };
  $('#cabinets').onclick = (e) => {
    const login = e.target.closest('[data-login]')?.dataset.login;
    if (login) ask(r.cabinets.find((c) => c.login === login));
  };
  if (wanted) ask(wanted);
}

$('#login-form').addEventListener('submit', async (e) => {
  e.preventDefault();
  const login = e.target.dataset.login;
  const r = await action(api('/api/login', { method: 'POST', body: { login, password: $('#login-password').value } }));
  if (r) enter(login).catch((ex) => toast(ex.message, true));
});

showLogin().catch((e) => toast(e.message, true));
