// Общие части для телефона и кабинетов: форма по описанию из контракта
// (info().fields) и карточка дела с шагами, журналом и действиями.
// Новый контракт появляется на страницах без изменений в этом файле.

import { $, esc, fmtTime, fmtDate, tenge, sha256File } from '/static/common.js';

const PAYROLL_HINT = 'Отметьте сотрудников и укажите начисление до вычетов.';

// ---------- форма ----------

/// Разметка полей. `ctx`: subjects, parts, years, semesters, employees.
export function formFields(fields, ctx) {
  return (fields || []).map((f) => {
    const attrs = `data-field="${esc(f.id)}" data-type="${esc(f.type)}"${f.required ? ' data-required' : ''}${f.secret ? ' data-secret' : ''}`;
    const list = (items) => `<select ${attrs}><option value="">— выберите —</option>${items.map((o) => `<option value="${esc(o.id)}">${esc(o.title)}</option>`).join('')}</select>`;
    const names = (values) => list((values || []).map((v) => ({ id: v, title: v })));
    let input;
    switch (f.type) {
      case 'select': input = list(f.options || []); break;
      case 'subject': input = list((ctx.subjects || []).map((s) => ({ id: s.id, title: s.name }))); break;
      case 'part': input = list((ctx.parts || []).map((p) => ({ id: p.id, title: p.label }))); break;
      case 'year': input = names(ctx.years); break;
      case 'semester': input = names(ctx.semesters); break;
      case 'textarea': input = `<textarea ${attrs} rows="3" maxlength="2000"></textarea>`; break;
      case 'number': input = `<input ${attrs} type="number" step="1" min="0" inputmode="numeric">`; break;
      case 'date': input = `<input ${attrs} type="date">`; break;
      case 'file': input = `<input ${attrs} type="file">`; break;
      case 'payroll': input = payrollField(attrs, ctx.employees || []); break;
      default: input = `<input ${attrs} type="text" maxlength="300">`;
    }
    const required = f.required ? ' <span class="minus" aria-hidden="true">*</span>' : '';
    return `<div class="field" ${f.when ? `data-when="${esc(f.when)}"` : ''}><label>${esc(f.label)}${required}</label>${input}</div>`;
  }).join('');
}

function payrollField(attrs, employees) {
  const rows = employees.filter((e) => e.status === 'registered' || e.status === 'approving');
  if (!rows.length) return `<p class="muted" ${attrs}>Сначала оформите хотя бы одного сотрудника на вкладке «Сотрудники».</p>`;
  return `<div ${attrs}><p class="small muted">${PAYROLL_HINT}</p><table>
    <tr><th></th><th>Сотрудник</th><th>Начислено, ₸</th></tr>
    ${rows.map((e) => `<tr>
      <td><input type="checkbox" data-employee="${esc(e.key)}" ${e.gross ? 'checked' : ''} style="width:auto" aria-label="Включить в ведомость"></td>
      <td>${esc(e.name)}<div class="small muted">${esc(e.position || '')}</div></td>
      <td><input type="number" min="1" step="1" data-gross="${esc(e.key)}" value="${e.gross || ''}" style="max-width:160px"></td>
    </tr>`).join('')}</table></div>`;
}

/// Показывает поля, которые относятся к выбранному виду (`when`).
export function wireForm(root) {
  const kind = root.querySelector('[data-field="kind"]');
  const update = () => root.querySelectorAll('[data-when]').forEach((el) => {
    el.classList.toggle('hidden', el.dataset.when !== kind?.value);
  });
  kind?.addEventListener('change', update);
  update();
}

/// Читает форму: `args` уходят в блокчейн, `secret` остаются на узле.
export async function readForm(root) {
  const args = {};
  const secret = {};
  for (const el of root.querySelectorAll('[data-field]')) {
    if (el.closest('.field')?.classList.contains('hidden')) continue;
    const label = el.closest('.field')?.querySelector('label')?.firstChild?.textContent || el.dataset.field;
    let value = '';
    if (el.dataset.type === 'file') {
      value = el.files?.[0] ? await sha256File(el.files[0]) : '';
    } else if (el.dataset.type === 'date') {
      // До конца выбранного дня по местному времени.
      value = el.value ? String(Math.floor(new Date(`${el.value}T23:59:00`).getTime() / 1000)) : '';
    } else if (el.dataset.type === 'payroll') {
      value = [...el.querySelectorAll('[data-employee]:checked')].map((box) => {
        const gross = el.querySelector(`[data-gross="${box.dataset.employee}"]`).value;
        if (!(Number(gross) > 0)) throw new Error('Укажите начисление каждому отмеченному сотруднику');
        return `${box.dataset.employee};${Number(gross)}`;
      }).join('\n');
    } else {
      value = (el.value || '').trim();
    }
    if (!value) {
      if ('required' in el.dataset) throw new Error(`Заполните поле «${label.trim()}»`);
      continue;
    }
    ('secret' in el.dataset ? secret : args)[el.dataset.field] = value;
  }
  return { args, secret };
}

// ---------- карточка дела ----------

const STEP = {
  done: ['ok', '✓'],
  wait: ['', '…'],
  rejected: ['err', '✕'],
  debt: ['warn', '!'],
};

function steps(list) {
  return list.length
    ? `<div class="steps">${list.map((s) => {
        const [cls, mark] = STEP[s.state] || ['', '…'];
        return `<span class="badge ${cls}">${mark} ${esc(s.role)}${s.note ? `: ${esc(s.note)}` : ''}</span>`;
      }).join('')}</div>`
    : '';
}

function payrollTable(data) {
  return `<div class="table-wrap"><table>
    <tr><th>Сотрудник</th><th>Начислено</th><th>ОПВ</th><th>ВОСМС</th><th>ИПН</th><th>На руки</th></tr>
    ${data.rows.map((r) => `<tr><td>${esc(r.name || `${r.key.slice(0, 8)}…`)}</td><td>${tenge(r.gross)}</td><td>${tenge(r.opv)}</td><td>${tenge(r.vosms)}</td><td>${tenge(r.ipn)}</td><td><b>${tenge(r.net)}</b></td></tr>`).join('')}
    <tr><td><b>Итого</b></td><td><b>${tenge(data.gross)}</b></td><td colspan="3">${tenge(data.gross - data.net)} удержано</td><td><b>${tenge(data.net)}</b></td></tr>
  </table></div>`;
}

/// Карточка дела. Кнопки действий получают `data-case` и `data-action`.
export function caseCard(c, extra = '') {
  const state = c.pending
    ? '<span class="badge warn">ждёт блока</span>'
    : c.closed ? '<span class="badge">закрыто</span>' : `<span class="badge ok">${c.data?.active ? 'действует' : 'в работе'}</span>`;
  const facts = [
    c.subject && `предмет: ${esc(c.subject)}`,
    c.held > 0 && `под холдом ${tenge(c.held)}`,
    c.deadline && !c.closed && !c.data?.valid_to && `${esc(c.data?.deadline_label || 'срок до')} ${fmtTime(c.deadline)}`,
    c.data?.overdue && '<span class="minus">просрочено</span>',
    c.data?.topic && esc(c.data.topic),
    c.data?.room && `комната: ${esc({ 2: 'на двоих', 3: 'на троих', any: 'любая' }[c.data.room] || c.data.room)}`,
    c.data?.partner && `партнёр: ${esc(c.data.partner)}`,
    c.data?.valid_to && `действует до ${fmtDate(c.data.valid_to)}`,
  ].filter(Boolean).join(' · ');
  const applicant = c.applicant_name
    ? `<div>${esc(c.applicant_name)}${c.applicant_number ? ` <span class="small muted">${esc(c.applicant_number)}</span>` : ''}</div>`
    : '';
  const secret = (c.private || []).map(([label, value]) => `<div class="small"><span class="muted">${esc(label)}:</span> ${esc(value)}</div>`).join('');
  const tampered = c.private_ok === false
    ? '<div class="notice err small">Эти поля изменили на узле: они не совпадают с хешем в блокчейне.</div>' : '';
  const log = c.log.length
    ? `<details><summary class="small muted">Журнал: ${c.log.length}</summary>${c.log.map((e) => `
        <div class="small log-item">${esc(e.text)}<div class="muted">${esc(e.by)} · ${e.time ? `${fmtTime(e.time)} · блок #${e.block}` : 'ждёт блока'}</div></div>`).join('')}
        <div class="small muted">Дело <span class="mono">${esc(c.id)}</span> по контракту <a href="/explorer#contract=${esc(c.contract)}" target="_blank">«${esc(c.contract_title)}», версия ${c.version}</a></div></details>`
    : '';
  return `<div class="case" id="case-${esc(c.id)}">
    <div class="row"><span class="case-icon" aria-hidden="true">${esc(c.icon || '📄')}</span><b class="spacer">${esc(c.title)}</b>${state}</div>
    ${applicant}
    <div>${esc(c.status)}</div>
    ${facts ? `<div class="small muted">${facts}</div>` : ''}
    ${steps(c.steps)}
    ${c.data?.rows ? payrollTable(c.data) : ''}
    ${secret}${tampered}${extra}
    ${c.actions.length && !c.pending ? `<div class="case-actions">${c.actions.map((a) => `
      <div class="case-action" data-form="${esc(c.id)}-${esc(a.id)}">
        ${formFields(a.fields, {})}
        <button class="small ${a.danger ? 'danger' : ''}" data-case="${esc(c.id)}" data-action="${esc(a.id)}">${esc(a.label)}</button>
      </div>`).join('')}</div>` : ''}
    ${log}
  </div>`;
}

/// Обновляет список карточек, не сбрасывая то, что человек уже вводит
/// и какие журналы он открыл.
export function renderCases(root, cases, empty, extra = () => '') {
  const snapshot = JSON.stringify(cases);
  if (root.dataset.snapshot === snapshot) return;
  if (root.contains(document.activeElement) && document.activeElement.matches('input, textarea, select')) return;
  const open = new Set([...root.querySelectorAll('details[open]')].map((d) => d.closest('.case')?.id));
  root.innerHTML = cases.length ? cases.map((c) => caseCard(c, extra(c))).join('') : `<p class="muted">${empty}</p>`;
  root.dataset.snapshot = snapshot;
  open.forEach((id) => id && $(`#${CSS.escape(id)} details`, root)?.setAttribute('open', ''));
}

/// Нажатие на действие в карточке: `run(case, action, args)`.
export function wireCaseActions(root, run) {
  root.addEventListener('click', async (e) => {
    const btn = e.target.closest('button[data-action]');
    if (!btn) return;
    btn.disabled = true;
    document.activeElement?.blur();
    await run(btn.dataset.case, btn.dataset.action, () => readForm(btn.closest('.case-action')).then((r) => r.args), btn.textContent.trim());
    btn.disabled = false;
  });
}
