// Подписывает операции тем же web/crypto.js, что и телефон, и кладёт их
// в tests/data/browser_txs.json. Тест на Rust проверяет подписи: строки в JS
// и в signing_bytes() обязаны совпадать.
// Запуск: node scripts/tx-vector.mjs > tests/data/browser_txs.json
import fs from 'node:fs';

const source = fs.readFileSync(new URL('../web/crypto.js', import.meta.url));
globalThis.window = { isSecureContext: true, crypto: globalThis.crypto };
const { generateIdentity, signTx, sealPrivate } = await import(`data:text/javascript;base64,${source.toString('base64')}`);

const me = await generateIdentity();
const note = await sealPrivate({ note: 'Нужна к пятнице 📄', city: 'Шымкент' });
const payloads = [
  { type: 'Transfer', to: 'ab'.repeat(32), amount: 1500, nonce: 1 },
  { type: 'Redeem', account: me.publicKey, amount: 1000, nonce: 2 },
  { type: 'OpenCase', contract: 'spravka', args: { kind: 'voenkomat', region: 'Алматы: «центр»; 1=2', lang: 'kk', private_hash: note.hash }, nonce: 3 },
  { type: 'CallCase', case: 'c-0123456789ab', action: 'vote', args: { credential: 'ff', candidate: '0' }, nonce: 4 },
  { type: 'OpenCase', contract: 'scholarship', args: {}, nonce: 5 },
];
const txs = [];
for (const p of payloads) txs.push(await signTx(me, p));
console.log(JSON.stringify({ txs, sealed: note }, null, 1));
