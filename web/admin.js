// Панель преподавателя: студенты, пара с QR, оценки, заказы, обозреватель.
// Запросы идут на /api/admin/* — браузер сам добавляет пароль (HTTP Basic),
// который спросил при открытии /admin.

import { api, $, esc, short, fmtTime, toast, setupTabs } from '/static/common.js';
import { mountExplorer } from '/static/explorer.js';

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

async function action(promise, okMessage) {
  try {
    const r = await promise;
    if (okMessage) toast(okMessage);
    return r;
  } catch (e) {
    toast(e.message, true);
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
         <td class="mono">${short(s.key)}</td><td>${statusText[s.status] || ''}</td><td>${s.balance}</td>
         <td>${s.status === 'requested' ? `<button class="small" data-approve="${s.key}">Подтвердить</button>` : ''}</td>
       </tr>`).join('')}`
    : '<tr><td class="muted">Заявок пока нет.</td></tr>';
}

$('#students').addEventListener('click', async (e) => {
  const key = e.target.dataset?.approve;
  if (!key) return;
  e.target.disabled = true;
  await action(api(`/api/admin/students/${key}/approve`, { method: 'POST' }), 'Регистрация отправлена в сеть');
  renderStudents();
});

async function renderRegisterLink() {
  const r = await api('/api/admin/register-link');
  $('#reg-qr').innerHTML = r.qr_svg;
  $('#reg-url').textContent = r.url;
  if (r.url.startsWith('http://') && !/\/\/(localhost|127\.0\.0\.1)/.test(r.url)) {
    $('#reg-url').insertAdjacentHTML('afterend', '<div class="notice warn small">Адрес не HTTPS: на телефоне браузер не даст создать ключ. Запустите туннель и откройте панель через его адрес или задайте public_url.</div>');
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
  const r = await action(api('/api/admin/lessons', { method: 'POST', body: { subject: $('#lesson-subject').value } }));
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
  $('#lesson-title').textContent = `${l.subject_name} · ${l.date} · отметились: ${l.checkins.length}`;
  $('#checkins').innerHTML = l.checkins.length
    ? l.checkins.map((c) => `<div class="list-item">
        <span class="spacer">${esc(c.name || short(c.student))}
          ${c.manual ? '<span class="badge warn">вручную, без подписи студента</span>' : '<span class="badge ok">подпись студента</span>'}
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
  toast(r.count ? `Пара закрыта, отметок: ${r.count}. Каждому +2 монеты, когда транзакция попадёт в блок` : 'Пара закрыта без отметок');
  if (document.fullscreenElement) document.exitFullscreen();
  closeLessonView();
});

$('#fullscreen').addEventListener('click', () => $('#qr-box').requestFullscreen?.());

// ---------- оценки ----------

async function renderGrades() {
  await loadStudents();
  const subject = $('#grades-subject').value;
  const data = await api('/api/admin/grades');
  const rows = registered().map((s) => {
    const g = data.students.find((x) => x.key === s.key)?.grades || [];
    const cells = info.parts.map((p) => {
      const cur = g.find((x) => x.subject === subject && x.part === p.id);
      const value = cur ? `<b>${cur.points}</b>${cur.pending ? ' <span class="badge warn">ждёт блока</span>' : ''}` : '<span class="muted">—</span>';
      return `<td><div class="row">${value}<span class="spacer"></span>
        <input class="points" type="number" min="0" step="1" placeholder="0–${p.max}" data-student="${s.key}" data-part="${p.id}">
        <button class="small secondary" data-grade="${s.key}|${p.id}">Поставить</button></div></td>`;
    }).join('');
    return `<tr><td>${esc(s.name || short(s.key))}</td>${cells}</tr>`;
  });
  $('#grades').innerHTML = rows.length
    ? `<tr><th>Студент</th>${info.parts.map((p) => `<th>${esc(p.label)} (0–${p.max})</th>`).join('')}</tr>${rows.join('')}`
    : '<tr><td class="muted">Зарегистрированных студентов пока нет.</td></tr>';
}

$('#grades').addEventListener('click', async (e) => {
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
         <td>${esc(o.item_name)}</td><td>${o.price}</td><td class="small">${fmtTime(o.time)}</td><td>${status[o.status]}</td>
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

// ---------- старт ----------

let explorerMounted = false;
function onTab(name) {
  ['students', 'orders', 'grades'].forEach((t) => clearInterval(timers[t]));
  if (name === 'students') every('students', renderStudents, 3000);
  if (name === 'orders') every('orders', renderOrders, 3000);
  if (name === 'grades') renderGrades();
  if (name === 'lesson' && !currentLesson) renderLessonStart();
  if (name === 'explorer' && !explorerMounted) {
    explorerMounted = true;
    mountExplorer($('#explorer'), {
      names: async () => {
        await loadStudents();
        return Object.fromEntries(students.filter((s) => s.name).map((s) => [s.key, s.name]));
      },
    });
  }
}

(async () => {
  info = await api('/api/info');
  $('#node-name').textContent = `узел «${info.node}»`;
  const subjects = info.subjects.map((s) => `<option value="${esc(s.id)}">${esc(s.name)}</option>`).join('');
  $('#lesson-subject').innerHTML = subjects;
  $('#grades-subject').innerHTML = subjects;
  await loadStudents();
  renderRegisterLink();
  setupTabs(onTab);
})();
