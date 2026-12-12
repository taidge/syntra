import { test, expect } from '@playwright/test';

test('the shell retires obsolete caches and leaves other applications alone', async ({ page }) => {
  await page.goto('/');
  await page.waitForLoadState('load');
  expect(await page.evaluate(async () => (await navigator.serviceWorker.getRegistrations()).length)).toBe(0);
  await page.evaluate(async () => {
    await caches.open('syntra-shell-v2');
    await caches.open('unrelated');
    await navigator.serviceWorker.register('/service-worker.js');
  });
  await expect.poll(() => page.evaluate(async () => ({
    registrations: (await navigator.serviceWorker.getRegistrations()).length,
    old: await caches.has('syntra-shell-v2'),
    other: await caches.has('unrelated'),
  }))).toEqual({ registrations: 0, old: false, other: true });
});
