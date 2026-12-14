// Бюллетень для тайного голосования: слепая подпись RSA (схема Чаума).
// То же самое на Rust — в src/blind.rs, числа должны совпадать до бита.
//
// Телефон создаёт одноразовый ключ и показывает избиркому его «в конверте»:
// число, умноженное на случайный множитель. Избирком ставит подпись на конверт,
// телефон снимает множитель — и подпись остаётся на самом ключе, хотя избирком
// его не видел.

const E = 65537n;
const KEY_BYTES = 256; // RSA-2048

const bytesToBig = (bytes) => BigInt('0x' + Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join(''));
const hexToBig = (hex) => BigInt('0x' + hex);

function modpow(base, exp, mod) {
  let result = 1n;
  base %= mod;
  while (exp > 0n) {
    if (exp & 1n) result = (result * base) % mod;
    base = (base * base) % mod;
    exp >>= 1n;
  }
  return result;
}

function modInverse(a, n) {
  let [t, newT, r, newR] = [0n, 1n, n, a % n];
  while (newR !== 0n) {
    const q = r / newR;
    [t, newT] = [newT, t - q * newT];
    [r, newR] = [newR, r - q * newR];
  }
  return ((t % n) + n) % n;
}

/// Сообщение → число чуть короче модуля: SHA-256 со счётчиком.
async function fullDomainHash(message) {
  const size = KEY_BYTES - 1;
  const out = new Uint8Array(Math.ceil(size / 32) * 32);
  for (let counter = 0; counter * 32 < size; counter++) {
    const data = new TextEncoder().encode(`unicoin-ballot|${counter}|${message}`);
    out.set(new Uint8Array(await crypto.subtle.digest('SHA-256', data)), counter * 32);
  }
  return bytesToBig(out.slice(0, size));
}

const ballotMessage = (caseId, voteKey) => `${caseId}|${voteKey}`;

/// Прячет одноразовый ключ: `blinded` уходит избиркому, `r` остаётся в телефоне.
export async function blind(n, caseId, voteKey) {
  const N = hexToBig(n);
  const r = bytesToBig(crypto.getRandomValues(new Uint8Array(KEY_BYTES - 1)));
  const m = await fullDomainHash(ballotMessage(caseId, voteKey));
  return { blinded: ((m * modpow(r, E, N)) % N).toString(16), r: r.toString(16) };
}

/// Снимает множитель с подписи и проверяет, что избирком подписал честно.
export async function unblind(n, caseId, voteKey, signature, r) {
  const N = hexToBig(n);
  const credential = (hexToBig(signature) * modInverse(hexToBig(r), N)) % N;
  const m = await fullDomainHash(ballotMessage(caseId, voteKey));
  if (modpow(credential, E, N) !== m) throw new Error('Избирком подписал бюллетень неверно');
  return credential.toString(16);
}
