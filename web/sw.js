// Service worker: делает страницу устанавливаемой как приложение.
//
// Данные (баланс, оценки) всегда берутся из сети: показывать устаревший
// баланс опаснее, чем честно сказать «нет связи». Кэшируется только оболочка
// страницы — чтобы без сети открывалось понятное сообщение, а не ошибка браузера.

const CACHE = 'unicoin-shell-v2';
const SHELL = ['/', '/static/style.css', '/static/common.js', '/static/crypto.js', '/static/cases.js', '/static/ballot.js',
  '/static/student.js', '/static/icon-192.png'];

self.addEventListener('install', (event) => {
  event.waitUntil(caches.open(CACHE).then((c) => c.addAll(SHELL)).then(() => self.skipWaiting()));
});

self.addEventListener('activate', (event) => {
  event.waitUntil(
    caches.keys()
      .then((keys) => Promise.all(keys.filter((k) => k !== CACHE).map((k) => caches.delete(k))))
      .then(() => self.clients.claim()),
  );
});

self.addEventListener('fetch', (event) => {
  const req = event.request;
  const url = new URL(req.url);
  // API, кабинеты и запросы к другим сайтам — мимо кэша.
  if (req.method !== 'GET' || url.origin !== location.origin || url.pathname.startsWith('/api/') || url.pathname.startsWith('/admin')) {
    return;
  }
  // Сначала сеть; без сети — оболочка из кэша.
  event.respondWith(
    fetch(req)
      .then((res) => {
        if (res.ok && SHELL.includes(url.pathname)) {
          const copy = res.clone();
          caches.open(CACHE).then((c) => c.put(req, copy));
        }
        return res;
      })
      .catch(() => caches.match(req).then((hit) => hit || caches.match('/'))),
  );
});
