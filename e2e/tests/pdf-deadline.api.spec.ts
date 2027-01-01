import { expect, test } from '@playwright/test';
import { existsSync } from 'node:fs';
import { readdir, readFile, writeFile } from 'node:fs/promises';
import { basename, dirname, join } from 'node:path';
import { authHeaders, createDocument, registerUser, uniqueEmail, uniqueUsername } from './helpers';

// Opt in only on the isolated server using scripts/pdf-stall.rs.
const instance = process.env.SYNTRA_E2E_PDF_STALL;
if (instance) test.use({ trace: 'on' });
if (instance) test('PDF document deadline includes worker queue and one retry', async ({request}, info) => {
  test.setTimeout(75_000);
  const user = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Timing@12345');
  const headers = authHeaders(user.token);
  const {response, body} = await createDocument(request, user.token, 'Deadline', 'writer');
  expect(response.status()).toBe(201);
  const endpoint = '/api/v1/documents/' + body.data.id + '/export/';
  const markers = async () => (await readdir(instance)).filter(name => /^stall-\d+$/.test(name));
  const start = performance.now();
  const print = async () => {
    const offset = performance.now() - start;
    const reply = await request.post(endpoint+'pdf', {headers, timeout: 55_000});
    const elapsed = performance.now() - start - offset;
    return {offset, elapsed, id:reply.headers()['x-request-id'], status:reply.status(), body:await reply.text()};
  };
  const busy = [print(), print()];
  await expect.poll(async () => (await markers()).length, {timeout:15_000}).toBe(4);
  // Both workers are now on their replacement. Queue a third request
  // whose browser, once started, will never even write an output file.
  await writeFile(join(instance,'before-output'), '');
  const rows = await Promise.all([...busy, print()]);
  await info.attach('pdf-deadlines.json', {body:JSON.stringify(rows), contentType:'application/json'});
  for (const row of rows) {
    expect(row.status, row.body).toBe(400);
    expect(row.body).toContain('PDF rendering timed out');
    expect(row.elapsed).toBeGreaterThanOrEqual(34_900);
    expect(row.elapsed).toBeLessThan(37_000);
  }
  const names = await markers();
  expect(names).toHaveLength(5);
  const outputs = await Promise.all(names.map(f => readFile(join(instance,f),'utf8')));
  expect(outputs.map(p => basename(p)).sort()).toEqual([
    'document.pdf','document.pdf','document.pdf','replacement.pdf','replacement.pdf',
  ]);
  const dirs = new Set(outputs.map(p => dirname(p)));
  expect(dirs.size).toBe(3);
  await expect.poll(() => [...dirs].filter(p => existsSync(p)), {timeout:12_000}).toEqual([]);
  expect(new Set(rows.map(row => row.id)).size).toBe(3);
  // Deletion can be observed just before the reaper logs its result.
  const readLog = async () => (await readFile(join(instance,'server.stdout.log'),'utf8')).split(/\r?\n/);
  const cleanups = (log: string[]) => log.filter(line => line.includes('PDF workspace cleanup'));
  await expect.poll(async () => cleanups(await readLog()).length).toBe(rows.length);
  const log = await readLog();
  const launches = new Set<string>();
  const slot = (line: string) => /slot_id=(\d+)/.exec(line)?.[1];
  for (const [i, row] of rows.entries()) {
    const stops = log.filter(line => line.includes('request_id=' + row.id) && line.includes('PDF browser stopped'));
    expect(stops).toHaveLength(i === 2 ? 1 : 2);
    expect(stops.filter(line => line.includes('restart=true'))).toHaveLength(i === 2 ? 0 : 1);
    const cleanup = cleanups(log).filter(line => line.includes('request_id=' + row.id));
    expect(cleanup).toHaveLength(1);
    expect(cleanup[0]).toContain('removed=true');
    expect(slot(cleanup[0])).toBeDefined();
    expect(stops.map(slot)).toContain(slot(cleanup[0]));
    for (const line of stops) {
      const name = 'stall-' + /browser_pid=(\d+)/.exec(line)?.[1];
      expect(names).toContain(name);
      launches.add(name);
      if (i === 2) {
        expect(line).toContain('bytes=0');
        expect(Number(/timeout_ms=(\d+)/.exec(line)?.[1])).toBeLessThan(15_000);
      } else {
        expect(line).toContain('receipt_ms=');
      }
    }
  }
  expect([...launches].sort()).toEqual(names.sort());
  const recovered = await request.post(endpoint+'docx', {headers, timeout:5_000});
  expect(recovered.status()).toBe(200);
  expect((await recovered.body()).subarray(0,2).toString()).toBe('PK');
});
