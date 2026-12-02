// Генерирует тестовый вектор: подпись Ed25519, сделанная через WebCrypto
// (тот же API crypto.subtle, что и в браузере телефона).
// Запуск: node scripts/webcrypto-vector.mjs
// Результат вставляется в tests/webcrypto_signature.rs.
const { subtle } = globalThis.crypto;

// Как на странице студента: секретный ключ неизвлекаемый.
const keys = await subtle.generateKey({ name: 'Ed25519' }, false, ['sign', 'verify']);
const pub = new Uint8Array(await subtle.exportKey('raw', keys.publicKey));
const hex = (b) => Array.from(b, (x) => x.toString(16).padStart(2, '0')).join('');
const student = hex(pub);

const checkin = `unicoin|checkin|l-3f9a1c|K7M2QX|${student}`;
const purchase = `unicoin|purchase|coffee|20|1|${student}`;
const sign = async (s) =>
  hex(new Uint8Array(await subtle.sign({ name: 'Ed25519' }, keys.privateKey, new TextEncoder().encode(s))));

console.log(JSON.stringify({
  student,
  checkin: { message: checkin, signature: await sign(checkin) },
  purchase: { message: purchase, signature: await sign(purchase) },
}, null, 2));
