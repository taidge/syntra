// Existing installations still check this URL for worker updates. Retire
// the cache-first shell so HTML and application modules upgrade together.
self.addEventListener('install', event => event.waitUntil(self.skipWaiting()));
self.addEventListener('activate', event => {
  event.waitUntil((async () => {
    const names = await caches.keys();
    await Promise.all(names
      .filter(name => /^(syntra|contrix)-shell-v[0-9]+$/.test(name))
      .map(name => caches.delete(name)));
    await self.registration.unregister();
  })());
});
