// Обозреватель: блоки и кто их подписал, смарт-контракты с кодом, деньги
// в обороте, чей сейчас слот и кнопка «Проверить цепочку».
// Используется на отдельной странице /explorer и во вкладке кабинета.

import { api, esc, short, fmtTime, tenge } from '/static/common.js';

/// «Выпущено − погашено = всё, что лежит на счетах»: таблица для людей.
export function renderSupply(m) {
  const row = (name, amount, note = '') => `<tr><td>${esc(name)}${note ? `<div class="small muted">${esc(note)}</div>` : ''}</td><td>${tenge(amount)}</td></tr>`;
  return `<table class="supply">
      ${row('Выпущено', m.issued, 'столько обычных тенге передано взамен (в модели)')}
      ${row('Погашено', m.redeemed, 'вернулись в обычные тенге')}
      <tr><td><b>В обороте</b></td><td><b>${tenge(m.circulating)}</b></td></tr>
    </table>
    <h3>Где они сейчас</h3>
    <table class="supply">
      ${m.accounts.map((a) => row(a.name, a.balance)).join('')}
      ${row('У людей, свободные', m.people.free, `счетов с деньгами: ${m.people.count}`)}
      ${row('У людей, маркированные', m.people.marked, 'только магазин, парковка и университет')}
      ${row('Под холдом в заявках', m.held)}
      ${row('В кассах контрактов', m.pools)}
    </table>
    <div class="notice ${m.ok ? 'ok' : 'err'}">${m.ok
      ? 'Сходится до тенге: сумма всех счетов равна выпущенному минус погашенное. Это проверяет каждый узел после каждого блока.'
      : 'Не сходится! Такой блок сеть не примет.'}</div>
    ${m.debts.count ? `<p class="small muted">Начислено, но ждёт пополнения фонда: ${tenge(m.debts.amount)} (${m.debts.count}).</p>` : ''}
    <p class="small muted">1 балл = ${tenge(m.rate)}. Учебная модель: настоящий цифровой тенге выпускает только Национальный банк.</p>`;
}

/// Простая подсветка Rhai: комментарии, строки, ключевые слова.
function highlight(code) {
  const token = /(\/\/[^\n]*)|("(?:[^"\\]|\\.)*")|\b(fn|let|if|else|for|in|return|throw|switch|this|true|false)\b/g;
  let out = '';
  let last = 0;
  for (const m of code.matchAll(token)) {
    out += esc(code.slice(last, m.index));
    out += `<span class="${m[1] ? 'c' : m[2] ? 's' : 'k'}">${esc(m[0])}</span>`;
    last = m.index + m[0].length;
  }
  return out + esc(code.slice(last));
}

export function mountExplorer(root, { names = async () => ({}) } = {}) {
  root.innerHTML = `
    <div class="card">
      <div class="row">
        <div class="spacer" id="ex-status">…</div>
        <button class="secondary" id="ex-validate">Проверить цепочку</button>
      </div>
      <div id="ex-validate-result" class="notice hidden"></div>
    </div>
    <div class="row" id="ex-nav" style="margin-bottom:16px">
      <button class="small" data-view="blocks">Блоки</button>
      <button class="small secondary" data-view="contracts">Смарт-контракты</button>
      <button class="small secondary" data-view="money">Деньги</button>
    </div>
    <div id="ex-blocks" data-pane="blocks"></div>
    <div id="ex-contracts" data-pane="contracts" class="hidden"></div>
    <div class="card hidden" data-pane="money"><h2>Цифровые тенге в сети</h2><div id="ex-money"></div></div>`;

  let contracts = [];
  let view = 'blocks';
  function openView(name) {
    view = name;
    root.querySelectorAll('#ex-nav button').forEach((b) => b.classList.toggle('secondary', b.dataset.view !== name));
    root.querySelectorAll('[data-pane]').forEach((p) => p.classList.toggle('hidden', p.dataset.pane !== name));
    if (name === 'money') loadMoney();
    if (name === 'contracts') listContracts();
  }
  root.querySelector('#ex-nav').addEventListener('click', (e) => e.target.dataset?.view && openView(e.target.dataset.view));

  async function loadMoney() {
    root.querySelector('#ex-money').innerHTML = renderSupply(await api('/api/money'));
  }

  function listContracts() {
    root.querySelector('#ex-contracts').innerHTML = `<div class="card"><h2>Смарт-контракты</h2>
      <p class="small muted">Правила лежат в блокчейне открытым кодом. Нажмите, чтобы прочитать.</p>
      <div class="request-grid">${contracts.map((c) => `<button class="request" data-contract="${esc(c.id)}"><span class="case-icon" aria-hidden="true">${esc(c.icon)}</span>
        <span><b>${esc(c.title)}</b><span class="small muted">${esc(c.summary)} · дел: ${c.cases}${c.pool ? ` · в кассе ${tenge(c.pool)}` : ''}</span></span></button>`).join('') || '<p class="muted">Контрактов в сети пока нет.</p>'}</div></div>`;
  }

  async function showContract(id) {
    const c = await api(`/api/contracts/${id}`);
    openView('contracts');
    root.querySelector('#ex-contracts').innerHTML = `<div class="card">
      <div class="row"><span class="case-icon" aria-hidden="true">${esc(c.icon)}</span><h2 class="spacer" style="margin:0">${esc(c.title)}</h2><button class="small secondary" data-view-list>Все контракты</button></div>
      <p>${esc(c.summary)}</p>
      <p class="small muted">Версия ${c.version} · развернул: ${esc(c.author)} · ${c.block != null ? `блок #${c.block}, ${fmtTime(c.time)}` : 'ждёт блока'} · дел: ${c.cases} · хеш кода <span class="mono">${c.code_hash.slice(0, 16)}…</span></p>
      ${c.params.length ? `<h3>Параметры</h3><table>${c.params.map((p) => `<tr><td>${esc(p.label)}</td><td><b>${esc(p.value)}</b></td></tr>`).join('')}</table>` : ''}
      <h3>Код</h3><pre class="code">${highlight(c.code)}</pre>
      ${c.versions.length > 1 ? `<h3>Версии</h3><table>${c.versions.map((v) => `<tr><td>${v.version}</td><td>${esc(v.author)}</td><td class="small">${v.block != null ? `блок #${v.block}, ${fmtTime(v.time)}` : 'ждёт блока'}</td><td class="mono small">${v.code_hash.slice(0, 16)}…</td></tr>`).join('')}</table>` : ''}
    </div>`;
  }
  root.querySelector('#ex-contracts').addEventListener('click', (e) => {
    const id = e.target.closest('[data-contract]')?.dataset.contract;
    if (id) showContract(id);
    if ('viewList' in (e.target.dataset || {})) listContracts();
  });

  let info = null;
  let nameMap = {};
  let shownTip = null;

  const validatorIndex = (key) => info.validators.findIndex((v) => v.public_key === key);
  const vname = (key) => {
    const i = validatorIndex(key);
    return i < 0 ? short(key) : `<span class="vname v${i % 3}">${esc(info.validators[i].name)}</span>`;
  };
  const who = (key) => {
    const t = info.teachers.find((m) => m.public_key === key);
    if (t) return `преподаватель ${esc(t.name)}`;
    const d = (info.deans || []).find((m) => m.public_key === key);
    if (d) return `офис регистратора: ${esc(d.name)}`;
    const r = (info.roles || []).find((m) => m.public_key === key);
    if (r) return esc(r.name);
    const v = info.validators.find((m) => m.public_key === key);
    if (v) return `валидатор ${esc(v.name)}`;
    return nameMap[key] ? `${esc(nameMap[key])} <span class="mono muted">${short(key)}</span>` : `<span class="mono">${short(key)}</span>`;
  };
  const subject = (id) => esc(info.subjects.find((s) => s.id === id)?.name || id);
  const item = (id) => esc(info.shop.find((s) => s.id === id)?.name || id);
  const contract = (id) => `<a href="#contract=${esc(id)}" data-open-contract="${esc(id)}">${esc(contracts.find((c) => c.id === id)?.title || id)}</a>`;
  const caseRef = (id) => `<span class="mono">${esc(id)}</span>`;
  /// Аргументы вызова: длинные (ключи, подписи, ведомости) обрезаются.
  const args = (a) => Object.entries(a || {}).map(([k, v]) => `<span class="small muted">${esc(k)}:</span> ${esc(v.length > 48 ? `${v.slice(0, 24)}…` : v)}`).join(' · ');
  const part = (id) => esc(info.parts.find((p) => p.id === id)?.label || id);

  function describe(tx) {
    const p = tx.payload;
    switch (p.type) {
      case 'RegisterStudent':
        return `<b>RegisterStudent</b> · студент ${who(p.student)}`;
      case 'Attendance': {
        const list = p.entries.map((e) => `${who(e.student)}${e.mark.kind === 'manual' ? ' <span class="badge warn">вручную, без подписи студента</span>' : ' <span class="badge ok">подпись студента</span>'}`);
        return `<b>Attendance</b> · ${subject(p.subject)}, ${esc(p.date)} · пара <span class="mono">${esc(p.lesson_id)}</span> · +${tenge(2 * info.tenge_per_point)} каждому<br>${list.join('<br>')}`;
      }
      case 'Grade':
        return `<b>Grade</b> · ${who(p.student)} · ${subject(p.subject)} · ${part(p.part)}: <b>${p.points}</b> <span class="small muted">(${tenge(p.points * info.tenge_per_point)})</span>`;
      case 'Purchase':
        return `<b>Purchase</b> · ${item(p.item)} за ${tenge(p.price)} · nonce ${p.nonce}`;
      case 'Parking':
        return `<b>Parking</b> · ${p.hours} ч за ${tenge(p.price)} · nonce ${p.nonce} <span class="small muted">(госномер в цепочку не пишется)</span>`;
      case 'GradeCorrection':
        return `<b>GradeCorrection</b> · ${who(p.student)} · ${subject(p.subject)} · ${part(p.part)}: <b>${p.old_points} → ${p.new_points}</b> · «${esc(p.reason)}»<br>
          <span class="badge ok">подпись преподавателя: ${who(p.teacher)}</span> <span class="badge ok">подпись офиса регистратора</span>`;
      case 'Assignment':
        return `<b>Assignment</b> · ${subject(p.subject)} · «${esc(p.title)}» · дедлайн ${fmtTime(p.deadline)}`;
      case 'Submission':
        return `<b>Submission</b> · задание <span class="mono">${esc(p.assignment)}</span> · SHA-256 файла <span class="mono">${esc(p.file_hash.slice(0, 16))}…</span> <span class="small muted">(сам файл — у студента)</span>`;
      case 'MigrateStudent':
        return `<b>MigrateStudent</b> · ${who(p.old)} → ${who(p.new)} <span class="small muted">(новый телефон)</span>`;
      case 'ProfileAnchor':
        return `<b>ProfileAnchor</b> · профиль ${who(p.student)} · хеш <span class="mono">${esc(p.profile_hash.slice(0, 16))}…</span> <span class="small muted">(сами данные — вне цепочки)</span>`;
      case 'Issue':
        return `<b>Issue</b> · выпуск №${p.serial}: <b>${tenge(p.amount)}</b> на счёт университета · «${esc(p.basis)}»`;
      case 'Redeem':
        return `<b>Redeem</b> · погашение ${tenge(p.amount)} со счёта ${p.account.length > 20 ? who(p.account) : esc(p.account)}`;
      case 'Transfer':
        return `<b>Transfer</b> · ${tenge(p.amount)} → ${who(p.to)}`;
      case 'RegisterEmployee':
        return `<b>RegisterEmployee</b> · сотрудник ${who(p.employee)}`;
      case 'DeployContract':
        return `<b>DeployContract</b> · ${contract(p.id)} · ${p.code.split('\n').length} строк кода`;
      case 'FundContract':
        return `<b>FundContract</b> · ${tenge(p.amount)} в кассу «${contract(p.contract)}»`;
      case 'OpenCase':
        return `<b>OpenCase</b> · ${contract(p.contract)}<br>${args(p.args)}`;
      case 'CallCase':
        return `<b>CallCase</b> · дело ${caseRef(p.case)} · <b>${esc(p.action)}</b>${{ vote: ' <span class="badge">одноразовый ключ: кто голосовал, неизвестно</span>', grant: ' <span class="badge">слепая подпись избиркома</span>' }[p.action] || ''}<br>${args(p.args)}`;
      case 'RunDeadline':
        return `<b>RunDeadline</b> · в деле ${caseRef(p.case)} наступил срок ${fmtTime(p.deadline)}: контракт сработал сам`;
      default:
        return esc(p.type);
    }
  }

  function renderBlocks(blocks) {
    const box = root.querySelector('#ex-blocks');
    const open = new Set([...box.querySelectorAll('details[open]')].map((d) => d.dataset.hash));
    box.innerHTML = blocks.slice().reverse().map((b) => {
      const i = b.index === 0 ? 0 : validatorIndex(b.validator);
      const head = b.index === 0
        ? `<b>#0</b> <span class="muted">genesis · хеш genesis.json и shop.json в prev_hash</span>`
        : `<b>#${b.index}</b> ${vname(b.validator)} <span class="muted">слот ${b.slot} · ${fmtTime(b.timestamp)} · транзакций: ${b.transactions.length}</span>`;
      const txs = b.transactions.map((tx) => `<div class="tx">${describe(tx)}<div class="small muted">подписал: ${who(tx.signer)}</div></div>`).join('');
      return `<details class="block v${Math.max(i, 0) % 3}" data-hash="${b.hash}" ${open.has(b.hash) ? 'open' : ''}>
        <summary>${head}<span class="spacer"></span><span class="mono muted">${b.hash.slice(0, 12)}…</span></summary>
        <div class="small muted mono" style="margin-top:8px">hash ${b.hash}<br>prev ${b.prev_hash}${b.signature ? `<br>подпись ${b.signature.slice(0, 32)}…` : ''}</div>
        ${txs}
      </details>`;
    }).join('');
  }

  async function tick() {
    try {
      const st = await api('/api/status');
      const left = st.slot_ms_left != null ? Math.ceil(st.slot_ms_left / 1000) : '';
      const ownerIdx = info.validators.findIndex((v) => v.name === st.slot_owner);
      root.querySelector('#ex-status').innerHTML = `
        Узел <b>${esc(st.node)}</b> · блоков: <b>${st.height + 1}</b> · в очереди: ${st.mempool}<br>
        <span class="small muted">Слот ${st.slot ?? '—'}: ход <span class="vname v${Math.max(ownerIdx, 0) % 3}">${esc(st.slot_owner || '—')}</span>, ещё ${left} с</span>`;
      if (st.tip !== shownTip) {
        nameMap = await names();
        contracts = await api('/api/contracts');
        if (view === 'money') loadMoney();
        renderBlocks(await api('/api/chain'));
        shownTip = st.tip;
      }
    } catch (e) {
      root.querySelector('#ex-status').innerHTML = `<span class="minus">Узел не отвечает: ${esc(e.message)}</span>`;
    }
  }

  root.querySelector('#ex-validate').addEventListener('click', async () => {
    const box = root.querySelector('#ex-validate-result');
    try {
      const r = await api('/api/chain/validate');
      box.className = `notice ${r.ok ? 'ok' : 'err'}`;
      box.textContent = r.ok
        ? `Цепочка корректна: ${r.blocks} блоков проверены от genesis, все подписи и хеши сходятся.`
        : `Цепочка испорчена: ${r.error}`;
    } catch (e) {
      box.className = 'notice err';
      box.textContent = e.message;
    }
  });

  root.querySelector('#ex-blocks').addEventListener('click', (e) => {
    const id = e.target.dataset?.openContract;
    if (id) { e.preventDefault(); showContract(id); }
  });

  (async () => {
    info = await api('/api/info');
    await tick();
    // Ссылка «по контракту …» из карточки дела.
    const wanted = location.hash.match(/^#contract=([a-z0-9_-]+)$/)?.[1];
    if (wanted) showContract(wanted);
    setInterval(tick, 1000);
  })();
}
