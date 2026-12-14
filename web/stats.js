// Статистика в кабинетах: плитки с главными числами, тенге по дням, заявки,
// посещаемость по предметам, итоговые оценки. Графики — простой SVG.
// Цвета рядов (--series-1/2) проверены валидатором палитры для обоих тем;
// у оранжевого в светлой теме контраст ниже 3:1, поэтому к каждому графику
// есть табличный вид, а значения подписаны или показаны в подсказке.

import { api, esc, tenge } from '/static/common.js';

const num = (n) => Number(n || 0).toLocaleString('ru-RU');

/// Столбик со скруглённым верхом (4px) и прямым основанием.
function colPath(x, y, w, h, r = 4) {
  if (h <= 0) return '';
  r = Math.min(r, w / 2, h);
  return `M${x},${y + h}V${y + r}Q${x},${y} ${x + r},${y}H${x + w - r}Q${x + w},${y} ${x + w},${y + r}V${y + h}Z`;
}

/// Горизонтальная полоса со скруглённым правым концом.
function barPath(x, y, w, h, r = 4) {
  if (w <= 0) return '';
  r = Math.min(r, h / 2, w);
  return `M${x},${y}H${x + w - r}Q${x + w},${y} ${x + w},${y + r}V${y + h - r}Q${x + w},${y + h} ${x + w - r},${y + h}H${x}Z`;
}

/// «Красивый» верх оси: 1, 2, 5 × 10^n.
function niceMax(v) {
  if (v <= 0) return 1;
  const p = 10 ** Math.floor(Math.log10(v));
  return [1, 2, 5, 10].map((m) => m * p).find((m) => m >= v);
}

function tile(label, value, note = '', hero = false) {
  return `<div class="stat-tile${hero ? ' hero' : ''}">
    <div class="stat-label">${esc(label)}</div>
    <div class="stat-value">${value}</div>
    ${note ? `<div class="stat-note">${note}</div>` : ''}
  </div>`;
}

/// Подсказка при наведении: общий элемент на график, текст из data-tip.
function wireTooltips(root) {
  root.querySelectorAll('.chart').forEach((chart) => {
    const tip = chart.querySelector('.chart-tip');
    const show = (target, x, y) => {
      tip.innerHTML = target.dataset.tip;
      tip.hidden = false;
      const box = chart.getBoundingClientRect();
      const left = Math.min(Math.max(x - box.left + 12, 0), box.width - tip.offsetWidth);
      tip.style.left = `${left}px`;
      tip.style.top = `${Math.max(y - box.top - tip.offsetHeight - 10, 0)}px`;
    };
    chart.querySelectorAll('[data-tip]').forEach((el) => {
      el.addEventListener('mousemove', (e) => show(el, e.clientX, e.clientY));
      el.addEventListener('focus', () => { const r = el.getBoundingClientRect(); show(el, r.left + r.width / 2, r.top); });
      el.addEventListener('mouseleave', () => { tip.hidden = true; });
      el.addEventListener('blur', () => { tip.hidden = true; });
    });
  });
}

/// Тенге по дням: два ряда столбиков рядом (начислено / потрачено).
function dailyChart(daily, W) {
  if (!daily.length) return '<p class="muted">Пока нет движений денег.</p>';
  const H = 220, left = 60, bottom = 28, top = 12;
  const max = niceMax(Math.max(...daily.map((d) => Math.max(d.issued, d.spent))));
  const band = (W - left) / daily.length;
  const bw = Math.min(24, (band - 12) / 2);
  const y = (v) => top + (H - top - bottom) * (1 - v / max);
  const ticks = [0, max / 2, max];
  const grid = ticks.map((t) => `<line x1="${left}" x2="${W}" y1="${y(t)}" y2="${y(t)}" class="grid"/>
      <text x="${left - 6}" y="${y(t) + 4}" class="tick" text-anchor="end">${num(t)}</text>`).join('');
  const bars = daily.map((d, i) => {
    const cx = left + band * i + band / 2;
    const x1 = cx - bw - 1, x2 = cx + 1; // 2px зазор между столбиками
    const tipText = `<b>${esc(d.day)}</b><br>Начислено: ${tenge(d.issued)}<br>Потрачено: ${tenge(d.spent)}`;
    return `<g>
      <path d="${colPath(x1, y(d.issued), bw, y(0) - y(d.issued))}" class="s1"/>
      <path d="${colPath(x2, y(d.spent), bw, y(0) - y(d.spent))}" class="s2"/>
      <text x="${cx}" y="${H - 8}" class="tick" text-anchor="middle">${esc(d.day.slice(5))}</text>
      <rect x="${left + band * i}" y="${top}" width="${band}" height="${H - top - bottom}" class="hit" tabindex="0" data-tip="${esc(tipText)}"/>
    </g>`;
  }).join('');
  return `<div class="chart">
      <div class="legend"><span><i class="sw s1"></i>Начислено</span><span><i class="sw s2"></i>Потрачено</span></div>
      <svg width="${W}" height="${H}" viewBox="0 0 ${W} ${H}" role="img" aria-label="Тенге по дням: начислено и потрачено">
        ${grid}<line x1="${left}" x2="${W}" y1="${y(0)}" y2="${y(0)}" class="axis"/>${bars}
      </svg>
      <div class="chart-tip" hidden></div>
    </div>
    <details><summary class="small muted">Таблицей</summary><table>
      <tr><th>День</th><th>Начислено</th><th>Потрачено</th></tr>
      ${daily.map((d) => `<tr><td>${esc(d.day)}</td><td>${tenge(d.issued)}</td><td>${tenge(d.spent)}</td></tr>`).join('')}
    </table></details>`;
}

/// Посещаемость: одна полоса на предмет (отметок всего), значение у конца полосы.
function attendanceChart(subjects, W) {
  const rows = subjects.filter((s) => s.lessons > 0);
  if (!rows.length) return '<p class="muted">Пар ещё не было.</p>';
  const rowH = 34, left = 120, right = 150;
  const H = rows.length * rowH + 8;
  const max = Math.max(...rows.map((s) => s.visits));
  const bars = rows.map((s, i) => {
    const y = 4 + i * rowH + (rowH - 20) / 2;
    const w = ((W - left - right) * s.visits) / max;
    const tipText = `<b>${esc(s.name)}</b><br>Пар: ${s.lessons}<br>Отметок: ${s.visits} (вручную ${s.manual})<br>В среднем на паре: ${(s.avg_per_lesson || 0).toFixed(1)}<br>Разных студентов: ${s.students}`;
    return `<g>
      <text x="${left - 8}" y="${y + 14}" class="label" text-anchor="end">${esc(s.name)}</text>
      <path d="${barPath(left, y, Math.max(w, 2), 20)}" class="s1"/>
      <text x="${left + w + 8}" y="${y + 14}" class="value">отметок: ${s.visits} · пар: ${s.lessons}</text>
      <rect x="0" y="${4 + i * rowH}" width="${W}" height="${rowH}" class="hit" tabindex="0" data-tip="${esc(tipText)}"/>
    </g>`;
  }).join('');
  return `<div class="chart">
    <svg width="${W}" height="${H}" viewBox="0 0 ${W} ${H}" role="img" aria-label="Отметок по предметам">${bars}
      <line x1="${left}" x2="${left}" y1="0" y2="${H}" class="axis"/></svg>
    <div class="chart-tip" hidden></div>
  </div>`;
}

/// Итоговые оценки по всем завершённым предметам: столбик на букву.
function lettersChart(subjects, W) {
  const totals = { A: 0, B: 0, C: 0, D: 0, FX: 0, F: 0 };
  subjects.forEach((s) => s.letters.forEach((l) => { totals[l.letter] += l.count; }));
  const entries = Object.entries(totals);
  const sum = entries.reduce((a, [, c]) => a + c, 0);
  if (!sum) return '<p class="muted">Завершённых предметов пока нет: нужны Атт 1, Атт 2 и Финал.</p>';
  const H = 200, bottom = 28, top = 22;
  const max = Math.max(...entries.map(([, c]) => c));
  const band = W / entries.length;
  const bw = 24;
  const y = (v) => top + (H - top - bottom) * (1 - v / max);
  const cols = entries.map(([letter, count], i) => {
    const cx = band * i + band / 2;
    const tipText = `<b>${letter}</b>: ${count} из ${sum} (${Math.round((count / sum) * 100)}%)`;
    return `<g>
      <path d="${colPath(cx - bw / 2, y(count), bw, y(0) - y(count))}" class="s1"/>
      <text x="${cx}" y="${y(count) - 6}" class="value" text-anchor="middle">${count}</text>
      <text x="${cx}" y="${H - 8}" class="label" text-anchor="middle">${letter}</text>
      <rect x="${band * i}" y="0" width="${band}" height="${H}" class="hit" tabindex="0" data-tip="${esc(tipText)}"/>
    </g>`;
  }).join('');
  return `<div class="chart">
    <svg width="${W}" height="${H}" viewBox="0 0 ${W} ${H}" role="img" aria-label="Распределение итоговых оценок">
      <line x1="0" x2="${W}" y1="${y(0)}" y2="${y(0)}" class="axis"/>${cols}</svg>
    <div class="chart-tip" hidden></div>
  </div>`;
}

export async function renderStats(root) {
  const s = await api('/api/admin/stats');
  const c = s.money;
  // Рисуем в реальную ширину карточки (минус её поля), без растягивания:
  // иначе столбики и подписи раздувались бы вместе с экраном.
  const W = Math.max(320, Math.floor((root.clientWidth || 672) - 34));
  root.innerHTML = `
    <div class="stat-row">
      ${tile('На счетах студентов', tenge(c.balance), `начислено ${tenge(c.issued)} · потрачено ${tenge(c.spent)}`, true)}
      ${tile('Студентов', num(s.students))}
      ${tile('Пар проведено', num(s.lessons))}
      ${tile('Потрачено в магазине', tenge(c.shop))}
      ${tile('На парковку', tenge(c.parking))}
      ${tile('Сдач заданий', num(s.submissions), `заданий: ${num(s.assignments)}`)}
    </div>
    <div class="card"><h2>Заявки по смарт-контрактам</h2>${s.cases.length ? `<div class="table-wrap"><table>
      <tr><th>Контракт</th><th>Всего</th><th>Закрыто</th><th>Просрочено отделом</th></tr>
      ${s.cases.map((x) => `<tr><td>${esc(x.title)}</td><td>${num(x.total)}</td><td>${num(x.closed)}</td><td>${num(x.overdue)}</td></tr>`).join('')}
    </table></div>` : '<p class="muted">Заявок пока не было.</p>'}</div>
    <div class="card"><h2>Тенге студентов по дням</h2>${dailyChart(s.daily, W)}</div>
    <div class="card"><h2>Посещаемость по предметам</h2>${attendanceChart(s.subjects, W)}</div>
    <div class="card"><h2>Итоговые оценки</h2>
      <p class="small muted">Предметы, по которым стоят все три оценки, по шкале РК.</p>
      ${lettersChart(s.subjects, W)}
      <details><summary class="small muted">Таблицей по предметам</summary><div class="table-wrap"><table>
        <tr><th>Предмет</th><th>Пар</th><th>Отметок</th><th>В среднем на паре</th><th>Завершили</th><th>Средний балл</th><th>A</th><th>B</th><th>C</th><th>D</th><th>FX</th><th>F</th></tr>
        ${s.subjects.map((x) => `<tr><td>${esc(x.name)}</td><td>${x.lessons}</td><td>${x.visits}</td>
          <td>${x.avg_per_lesson == null ? '—' : x.avg_per_lesson.toFixed(1)}</td><td>${x.completed}</td>
          <td>${x.average == null ? '—' : x.average.toFixed(1)}</td>${x.letters.map((l) => `<td>${l.count}</td>`).join('')}</tr>`).join('')}
      </table></div></details>
    </div>
    <div class="card"><h2>Магазин: продано и осталось</h2><div class="table-wrap"><table>
      <tr><th>Товар</th><th>Продано</th><th>Осталось</th></tr>
      ${s.sold.map((i) => `<tr><td>${esc(i.name)}</td><td>${i.sold}</td><td>${i.stock == null ? 'без ограничений' : Math.max(i.stock - i.sold, 0)}</td></tr>`).join('')}
    </table></div></div>`;
  wireTooltips(root);
}
