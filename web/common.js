// Общие мелочи для страниц: запросы к API, форматирование, уведомления.

export async function api(path, { method = 'GET', body, headers = {} } = {}) {
  const res = await fetch(path, {
    method,
    headers: {
      // Бесплатный ngrok иначе отвечает на запросы страницей-предупреждением.
      'ngrok-skip-browser-warning': '1',
      ...(body ? { 'content-type': 'application/json' } : {}),
      ...headers,
    },
    body: body ? JSON.stringify(body) : undefined,
  });
  const text = await res.text();
  let data = null;
  try { data = text ? JSON.parse(text) : null; } catch { data = null; }
  if (!res.ok) throw new Error((data && data.error) || text || `ошибка ${res.status}`);
  return data;
}

export const $ = (sel, root = document) => root.querySelector(sel);

export function esc(s) {
  return String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
}

export const short = (key) => (key && key.length > 16 ? `${key.slice(0, 8)}…${key.slice(-4)}` : key || '');

export function fmtTime(secs) {
  if (!secs) return '';
  return new Date(secs * 1000).toLocaleString('ru-RU', { day: '2-digit', month: '2-digit', hour: '2-digit', minute: '2-digit', second: '2-digit' });
}

export function signed(n) {
  return n > 0 ? `<span class="plus">+${n}</span>` : `<span class="minus">−${Math.abs(n)}</span>`;
}

/// SHA-256 файла в hex. Файл читается в браузере и никуда не отправляется.
export async function sha256File(file) {
  const digest = await crypto.subtle.digest('SHA-256', await file.arrayBuffer());
  return Array.from(new Uint8Array(digest), (b) => b.toString(16).padStart(2, '0')).join('');
}

/// Статус сдачи относительно дедлайна.
export function onTimeBadge(onTime) {
  if (onTime == null) return '<span class="badge warn">ждёт блока</span>';
  return onTime ? '<span class="badge ok">до дедлайна</span>' : '<span class="badge err">после дедлайна</span>';
}

export function fmtClock(secs) {
  if (!secs) return '';
  return new Date(secs * 1000).toLocaleTimeString('ru-RU', { hour: '2-digit', minute: '2-digit' });
}

/// «1 ч 05 мин» до момента `until`.
export function fmtLeft(until, now) {
  const s = Math.max(0, until - now);
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  return h ? `${h} ч ${String(m).padStart(2, '0')} мин` : `${m} мин`;
}

const gpaText = (g) => (g == null ? '—' : g.toFixed(2));

/// Статус записи профиля в блокчейне: подтверждён, изменён или ещё не записан.
export function anchorBadge(anchor) {
  if (!anchor) return '<span class="badge">ЕНТ и прошлые семестры ещё не записаны в блокчейн</span>';
  if (!anchor.matches) return '<span class="badge err">Данные профиля изменены вне блокчейна — не совпадают с записью</span>';
  if (anchor.block == null) return '<span class="badge warn">Хеш профиля ждёт блока</span>';
  return `<span class="badge ok">Профиль подтверждён блоком #${anchor.block}</span>`;
}

/// Транскрипт: сводка, таблица по семестрам с GPA каждого семестра.
export function renderTranscript(t) {
  const semesters = t.semesters.map((sem) => {
    const rows = t.rows.filter((r) => r.semester === sem.name).map((r) => `
      <tr>
        <td>${esc(r.subject)}</td><td>${r.credits}</td>
        <td>${r.points}${r.complete ? '' : ' <span class="small muted">в процессе</span>'}</td>
        <td><b>${r.letter ? esc(r.letter) : '—'}</b></td><td>${r.gpa == null ? '—' : r.gpa.toFixed(2)}</td>
      </tr>`).join('');
    return `
      <h3 style="margin:16px 0 6px">${esc(sem.name)} <span class="small muted">· GPA ${gpaText(sem.gpa)} · кредитов ${sem.credits}</span></h3>
      <div class="table-wrap"><table>
        <tr><th>Предмет</th><th>Кредиты</th><th>Баллы</th><th>Оценка</th><th>GPA</th></tr>${rows}
      </table></div>`;
  }).join('');
  return `
    <div class="row" style="gap:24px; align-items:flex-end">
      <div><div class="small muted">GPA</div><div class="balance">${gpaText(t.gpa)}</div></div>
      <div><div class="small muted">Кредиты</div><b style="font-size:22px">${t.credits}</b></div>
      <div><div class="small muted">ЕНТ</div><b style="font-size:22px">${t.ent ?? '—'}</b></div>
      ${t.group ? `<div><div class="small muted">Группа</div><b style="font-size:22px">${esc(t.group)}</b></div>` : ''}
    </div>
    <p style="margin:10px 0 0">${anchorBadge(t.anchor)}</p>
    ${semesters || '<p class="muted">Оценок пока нет.</p>'}
    <p class="small muted">Шкала РК: A 95–100 (4.0), A− 90–94, B+ 85–89, B 80–84, B− 75–79, C+ 70–74, C 65–69, C− 60–64, D+ 55–59, D 50–54, F 0–49. Текущий семестр — по оценкам из блокчейна; предмет засчитывается, когда стоят Атт 1, Атт 2 и Финал.</p>`;
}

let toastTimer = null;
export function toast(message, isError = false) {
  let el = document.querySelector('.toast');
  if (!el) {
    el = document.createElement('div');
    document.body.appendChild(el);
  }
  el.className = `toast${isError ? ' err' : ''}`;
  el.textContent = message;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => el.remove(), isError ? 6000 : 3500);
}

/// Вкладки: кнопки `nav.tabs button[data-tab]` переключают `section[data-tab]`.
export function setupTabs(onChange) {
  const buttons = document.querySelectorAll('nav.tabs button[data-tab]');
  const show = (name) => {
    buttons.forEach((b) => b.classList.toggle('active', b.dataset.tab === name));
    document.querySelectorAll('section[data-tab]').forEach((s) => s.classList.toggle('hidden', s.dataset.tab !== name));
    try { sessionStorage.setItem('tab:' + location.pathname, name); } catch {}
    onChange?.(name);
  };
  buttons.forEach((b) => b.addEventListener('click', () => show(b.dataset.tab)));
  let initial = buttons[0]?.dataset.tab;
  try { initial = sessionStorage.getItem('tab:' + location.pathname) || initial; } catch {}
  if (![...buttons].some((b) => b.dataset.tab === initial)) initial = buttons[0]?.dataset.tab;
  show(initial);
  return show;
}
