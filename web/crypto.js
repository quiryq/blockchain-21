// Ключ студента: Ed25519, создаётся и хранится в браузере телефона.
//
// Основной путь — WebCrypto: секретный ключ создаётся неизвлекаемым
// (extractable = false) и лежит в IndexedDB как объект CryptoKey. Страница
// не может прочитать его байты, только подписать им. Из телефона он не уходит.
//
// Запасной путь для браузеров без Ed25519 в WebCrypto — библиотека
// @noble/ed25519 с CDN. Там секретный ключ — обычные байты в IndexedDB.

const DB_NAME = 'unicoin';
const STORE = 'keys';
const NOBLE_URL = 'https://cdn.jsdelivr.net/npm/@noble/ed25519@2.1.0/+esm';

export const toHex = (bytes) => Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join('');

function openDb() {
  return new Promise((resolve, reject) => {
    const req = indexedDB.open(DB_NAME, 1);
    req.onupgradeneeded = () => req.result.createObjectStore(STORE);
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error);
  });
}

async function withStore(mode, fn) {
  const db = await openDb();
  return new Promise((resolve, reject) => {
    const tx = db.transaction(STORE, mode);
    const req = fn(tx.objectStore(STORE));
    tx.oncomplete = () => resolve(req.result);
    tx.onerror = () => reject(tx.error);
  });
}

let noble = null;
async function loadNoble() {
  if (!noble) noble = await import(NOBLE_URL);
  return noble;
}

function requireSecureContext() {
  if (!window.isSecureContext || !window.crypto || !crypto.subtle) {
    throw new Error('Страница открыта не по HTTPS: браузер не даёт создать ключ. Откройте адрес, который начинается с https://');
  }
}

/// Новый ключ без сохранения. `kind` — каким способом он сделан.
export async function generateIdentity() {
  requireSecureContext();
  try {
    const keys = await crypto.subtle.generateKey({ name: 'Ed25519' }, false, ['sign', 'verify']);
    const raw = new Uint8Array(await crypto.subtle.exportKey('raw', keys.publicKey));
    return { kind: 'webcrypto', privateKey: keys.privateKey, publicKey: toHex(raw) };
  } catch (e) {
    // Старый браузер: Ed25519 в WebCrypto нет.
    const ed = await loadNoble();
    const secret = ed.utils.randomPrivateKey();
    const pub = await ed.getPublicKeyAsync(secret);
    return { kind: 'noble', secret, publicKey: toHex(pub) };
  }
}

export async function loadIdentity() {
  try {
    return (await withStore('readonly', (s) => s.get('me'))) || null;
  } catch {
    return null;
  }
}

export async function createIdentity() {
  const id = await generateIdentity();
  await withStore('readwrite', (s) => s.put(id, 'me'));
  return id;
}

export async function forgetIdentity() {
  await withStore('readwrite', (s) => s.delete('me'));
}

/// Одноразовые ключи для голосования лежат рядом с основным.
export const saveItem = (name, value) => withStore('readwrite', (s) => s.put(value, name));
export const loadItem = async (name) => {
  try { return (await withStore('readonly', (s) => s.get(name))) || null; } catch { return null; }
};

/// Подпись строки `message` (UTF-8) в hex.
export async function sign(id, message) {
  const data = new TextEncoder().encode(message);
  if (id.kind === 'webcrypto') {
    const sig = await crypto.subtle.sign({ name: 'Ed25519' }, id.privateKey, data);
    return toHex(new Uint8Array(sig));
  }
  const ed = await loadNoble();
  return toHex(await ed.signAsync(data, id.secret));
}

// Подписываемые строки — ровно те же, что собирает узел на Rust
// (src/transaction.rs: checkin_message и purchase_message).
export const checkinMessage = (lesson, code, student) => `unicoin|checkin|${lesson}|${code}|${student}`;
export const purchaseMessage = (item, price, nonce, student) =>
  `unicoin|purchase|${item}|${price}|${nonce}|${student}`;
export const parkingMessage = (hours, price, nonce, student) =>
  `unicoin|parking|${hours}|${price}|${nonce}|${student}`;
export const transcriptAccessMessage = (student, timestamp) =>
  `unicoin|transcript|${student}|${timestamp}`;
export const submissionMessage = (assignment, fileHash, student) =>
  `unicoin|submit|${assignment}|${fileHash}|${student}`;

// ---------- цифровой тенге и смарт-контракты ----------

export async function sha256Text(text) {
  return toHex(new Uint8Array(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(text))));
}

/// Хеш аргументов вызова: `<длина>:<ключ>=<длина>:<значение>;` по порядку
/// ключей, длины в байтах UTF-8. То же считает args_hash в src/transaction.rs.
export async function argsHash(args) {
  const size = (s) => new TextEncoder().encode(s).length;
  const text = Object.keys(args).sort().map((k) => `${size(k)}:${k}=${size(args[k])}:${args[k]};`).join('');
  return sha256Text(text);
}

/// Что подписывается для каждого типа операции (signing_bytes на Rust).
async function payloadMessage(p, signer) {
  switch (p.type) {
    case 'Transfer': return `unicoin|transfer|${p.to}|${p.amount}|${p.nonce}|${signer}`;
    case 'Redeem': return `unicoin|redeem|${p.account}|${p.amount}|${p.nonce}|${signer}`;
    case 'OpenCase': return `unicoin|open|${p.contract}|${await argsHash(p.args)}|${p.nonce}|${signer}`;
    case 'CallCase': return `unicoin|call|${p.case}|${p.action}|${await argsHash(p.args)}|${p.nonce}|${signer}`;
    default: throw new Error(`неизвестная операция ${p.type}`);
  }
}

/// Готовая транзакция: её можно сразу отправлять в /api/tx.
export async function signTx(id, payload) {
  const signer = id.publicKey;
  return { payload, signer, signature: await sign(id, await payloadMessage(payload, signer)) };
}

/// Поля заявки, которые остаются вне блокчейна: соль и хеш для `private_hash`.
export async function sealPrivate(fields) {
  const salt = toHex(crypto.getRandomValues(new Uint8Array(16)));
  return { sealed: { salt, fields }, hash: await argsHash({ ...fields, salt }) };
}
