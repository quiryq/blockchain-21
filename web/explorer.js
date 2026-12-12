// Обозреватель блоков: кто подписал каждый блок, что внутри,
// чей сейчас слот и кнопка «Проверить цепочку».
// Используется на отдельной странице /explorer и во вкладке панели.

import { api, esc, short, fmtTime } from '/static/common.js';

export function mountExplorer(root, { names = async () => ({}) } = {}) {
  root.innerHTML = `
    <div class="card">
      <div class="row">
        <div class="spacer" id="ex-status">…</div>
        <button class="secondary" id="ex-validate">Проверить цепочку</button>
      </div>
      <div id="ex-validate-result" class="notice hidden"></div>
    </div>
    <div id="ex-blocks"></div>`;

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
    if (d) return `деканат: ${esc(d.name)}`;
    return nameMap[key] ? `${esc(nameMap[key])} <span class="mono muted">${short(key)}</span>` : `<span class="mono">${short(key)}</span>`;
  };
  const subject = (id) => esc(info.subjects.find((s) => s.id === id)?.name || id);
  const item = (id) => esc(info.shop.find((s) => s.id === id)?.name || id);
  const part = (id) => esc(info.parts.find((p) => p.id === id)?.label || id);

  function describe(tx) {
    const p = tx.payload;
    switch (p.type) {
      case 'RegisterStudent':
        return `<b>RegisterStudent</b> · студент ${who(p.student)}`;
      case 'Attendance': {
        const list = p.entries.map((e) => `${who(e.student)}${e.mark.kind === 'manual' ? ' <span class="badge warn">вручную, без подписи студента</span>' : ' <span class="badge ok">подпись студента</span>'}`);
        return `<b>Attendance</b> · ${subject(p.subject)}, ${esc(p.date)} · пара <span class="mono">${esc(p.lesson_id)}</span> · +2 монеты каждому<br>${list.join('<br>')}`;
      }
      case 'Grade':
        return `<b>Grade</b> · ${who(p.student)} · ${subject(p.subject)} · ${part(p.part)}: <b>${p.points}</b>`;
      case 'Purchase':
        return `<b>Purchase</b> · ${item(p.item)} за ${p.price} монет · nonce ${p.nonce}`;
      case 'Parking':
        return `<b>Parking</b> · ${p.hours} ч за ${p.price} монет · nonce ${p.nonce} <span class="small muted">(госномер в цепочку не пишется)</span>`;
      case 'GradeCorrection':
        return `<b>GradeCorrection</b> · ${who(p.student)} · ${subject(p.subject)} · ${part(p.part)}: <b>${p.old_points} → ${p.new_points}</b> · «${esc(p.reason)}»<br>
          <span class="badge ok">подпись преподавателя: ${who(p.teacher)}</span> <span class="badge ok">подпись деканата</span>`;
      case 'Assignment':
        return `<b>Assignment</b> · ${subject(p.subject)} · «${esc(p.title)}» · дедлайн ${fmtTime(p.deadline)}`;
      case 'Submission':
        return `<b>Submission</b> · задание <span class="mono">${esc(p.assignment)}</span> · SHA-256 файла <span class="mono">${esc(p.file_hash.slice(0, 16))}…</span> <span class="small muted">(сам файл — у студента)</span>`;
      case 'MigrateStudent':
        return `<b>MigrateStudent</b> · ${who(p.old)} → ${who(p.new)} <span class="small muted">(новый телефон)</span>`;
      case 'ProfileAnchor':
        return `<b>ProfileAnchor</b> · профиль ${who(p.student)} · хеш <span class="mono">${esc(p.profile_hash.slice(0, 16))}…</span> <span class="small muted">(сами данные — вне цепочки)</span>`;
      default:
        return esc(p.type);
    }
  }

  function renderBlocks(blocks) {
    root.querySelector('#ex-blocks').innerHTML = blocks.slice().reverse().map((b) => {
      const i = b.index === 0 ? 0 : validatorIndex(b.validator);
      const head = b.index === 0
        ? `<b>#0</b> <span class="muted">genesis · хеш genesis.json и shop.json в prev_hash</span>`
        : `<b>#${b.index}</b> ${vname(b.validator)} <span class="muted">слот ${b.slot} · ${fmtTime(b.timestamp)} · транзакций: ${b.transactions.length}</span>`;
      const txs = b.transactions.map((tx) => `<div class="tx">${describe(tx)}<div class="small muted">подписал: ${who(tx.signer)}</div></div>`).join('');
      return `<details class="block v${Math.max(i, 0) % 3}">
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

  (async () => {
    info = await api('/api/info');
    await tick();
    setInterval(tick, 1000);
  })();
}
