// Общие мелочи для страниц: запросы к API, форматирование, уведомления.

/// Кабинет, от имени которого идут запросы этой вкладки (см. cabinet.rs).
let cabinet = null;
export const setCabinet = (login) => { cabinet = login; };

export async function api(path, { method = 'GET', body, headers = {} } = {}) {
  const res = await fetch(path, {
    method,
    headers: {
      // Бесплатный ngrok иначе отвечает на запросы страницей-предупреждением.
      'ngrok-skip-browser-warning': '1',
      ...(body ? { 'content-type': 'application/json' } : {}),
      ...(cabinet ? { 'x-cabinet': cabinet } : {}),
      ...headers,
    },
    body: body ? JSON.stringify(body) : undefined,
  });
  const text = await res.text();
  let data = null;
  try { data = text ? JSON.parse(text) : null; } catch { data = null; }
  if (!res.ok) {
    const error = new Error((data && data.error) || text || `ошибка ${res.status}`);
    error.status = res.status;
    throw error;
  }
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

/// «52 372 ₸» с неразрывными пробелами.
export const tenge = (n) => `${Number(n || 0).toLocaleString('ru-RU')}\u00a0₸`;

export function signed(n) {
  if (n === 0) return '';
  return n > 0 ? `<span class="plus">+${tenge(n)}</span>` : `<span class="minus">−${tenge(Math.abs(n))}</span>`;
}

export const fmtDate = (secs) => (secs ? new Date(secs * 1000).toLocaleDateString('ru-RU') : '');

/// Скопировать или поделиться ссылкой (на телефоне — системное меню).
export async function shareLink(title, url) {
  try {
    if (navigator.share) await navigator.share({ title, url });
    else { await navigator.clipboard.writeText(url); toast('Ссылка скопирована'); }
  } catch {}
}

/// Понятное сообщение по коду ошибки геолокации (1 — запрещено,
/// 2 — место не определилось, 3 — не успели).
function geoError(e) {
  const iphone = /iPhone|iPad|iPod/.test(navigator.userAgent);
  const messages = {
    1: iphone
      ? 'Доступ к геопозиции запрещён (код 1). На iPhone проверьте два места: «Настройки → Конфиденциальность и безопасность → Службы геолокации» — включены, а ниже «Сайты Safari» — «При использовании»; и в Safari «аА» в адресной строке → «Настройки веб-сайта» → «Геопозиция» → «Разрешить». Потом обновите страницу.'
      : 'Доступ к геопозиции запрещён (код 1). Разрешите его в настройках сайта (значок слева от адреса) и обновите страницу.',
    2: 'Телефон не смог определить место (код 2). Включите Wi-Fi — даже без подключения он помогает найти место — и попробуйте ещё раз.',
    3: 'Не успели определить геопозицию (код 3). Нажмите ещё раз — лучше ближе к окну.',
  };
  return new Error(messages[e?.code] || `Геопозиция недоступна: ${e?.message || 'неизвестная ошибка'}`);
}

/// Координаты устройства. Сначала быстрый запрос по Wi-Fi и вышкам: в помещении
/// GPS может искать спутники дольше минуты, и iPhone отвечает таймаутом.
/// Не вышло — повтор с GPS и долгим ожиданием. Запрет доступа не повторяем.
export async function getPosition() {
  if (!navigator.geolocation) throw new Error('Браузер не умеет определять геопозицию');
  const once = (options) => new Promise((resolve, reject) => {
    navigator.geolocation.getCurrentPosition(
      (p) => resolve({ lat: p.coords.latitude, lon: p.coords.longitude, accuracy: p.coords.accuracy }),
      reject,
      options,
    );
  });
  try {
    return await once({ enableHighAccuracy: false, timeout: 10000, maximumAge: 120000 });
  } catch (e) {
    if (e?.code === 1) throw geoError(e);
    try {
      return await once({ enableHighAccuracy: true, timeout: 25000, maximumAge: 0 });
    } catch (e2) {
      throw geoError(e2);
    }
  }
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
    <p class="small muted">Шкала РК: A 95–100 (4.0), A− 90–94, B+ 85–89, B 80–84, B− 75–79, C+ 70–74, C 65–69, C− 60–64, D+ 55–59, D 50–54, FX 25–49 (пересдача), F 0–24. Текущий семестр — по оценкам из блокчейна; предмет засчитывается, когда стоят Атт 1, Атт 2 и Финал.</p>`;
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
export function setupTabs(onChange, key = location.pathname) {
  const buttons = [...document.querySelectorAll('nav.tabs button[data-tab]')].filter((b) => !b.classList.contains('hidden'));
  const show = (name) => {
    buttons.forEach((b) => b.classList.toggle('active', b.dataset.tab === name));
    document.querySelectorAll('section[data-tab]').forEach((s) => s.classList.toggle('hidden', s.dataset.tab !== name));
    try { sessionStorage.setItem('tab:' + key, name); } catch {}
    onChange?.(name);
  };
  buttons.forEach((b) => { b.onclick = () => show(b.dataset.tab); });
  let initial = buttons[0]?.dataset.tab;
  try { initial = sessionStorage.getItem('tab:' + key) || initial; } catch {}
  if (!buttons.some((b) => b.dataset.tab === initial)) initial = buttons[0]?.dataset.tab;
  show(initial);
  return show;
}
