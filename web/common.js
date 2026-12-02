// Общие мелочи для страниц: запросы к API, форматирование, уведомления.

export async function api(path, { method = 'GET', body } = {}) {
  const res = await fetch(path, {
    method,
    headers: body ? { 'content-type': 'application/json' } : {},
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
