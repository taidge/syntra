import { test, postOffice, chooseOffice } from './office-inputs';
import { expect, APIRequestContext, APIResponse, Page, Response } from '@playwright/test';
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { PDFDocument, StandardFonts, degrees, rgb } from 'pdf-lib';
import { readFile, writeFile } from 'node:fs/promises';
import { resolve } from 'node:path';
import { registerUser, uniqueEmail, uniqueUsername, createDocument } from './helpers';

test.describe('PDF workflows @ui', () => {
  // The ETag race needs both PDF permits. Keep its concurrent writes isolated
  // from other PDF workflows without skipping later cases after a failure.
  test.describe.configure({mode: 'default'});
  test.setTimeout(180_000);

  async function account(page: Page, request: APIRequestContext) {
    const auth = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Test@12345');
    const headers = { Authorization: `Bearer ${auth.token}` };
    const user = (await (await request.get('/api/v1/auth/me', { headers })).json()).data;
    await page.addInitScript(({ token, user }) => {
      localStorage.setItem('syntra.auth', JSON.stringify({ token, user }));
      localStorage.setItem('locale', 'en');
    }, { token: auth.token, user });
    return { ...auth, headers };
  }

  async function sourcePdf() {
    const document = await PDFDocument.create();
    const font = await document.embedFont(StandardFonts.Helvetica);
    for (const text of ['PDF source first page', 'PDF source second page']) {
      const page = document.addPage([612, 792]);
      page.drawText(text, { x: 60, y: 700, size: 24, font, color: rgb(.1, .2, .4) });
    }
    const corners = await document.embedPng('iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAIAAAD91JpzAAAACXBIWXMAAA7EAAAOxAGVKw4bAAAAFElEQVR4nGP4z8DAAMIM///vYwAAHm0EuyE1uhIAAAAASUVORK5CYII=');
    document.getPage(1).drawImage(corners, { x: 300, y: 220, width: 60, height: 40 });
    return Buffer.from(await document.save());
  }

  async function upload(request: APIRequestContext, headers: Record<string, string>, buffer: Buffer, name: string, parent?: string) {
    const response = await postOffice(request, { headers, multipart: { file: { name, mimeType: 'application/pdf', buffer }, ...(parent ? { parent_id: parent } : {}) } });
    expect(response.status(), await response.text()).toBe(201);
    return (await response.json()).data;
  }

  function recordRevision(response: APIResponse | Response, client: 'api' | 'browser', elapsedMs: number) {
    const request_id = response.headers()['x-request-id'];
    expect(request_id).toBeTruthy();
    const operation = response.url().endsWith('/restore') ? 'restore' : 'save';
    const elapsed_us = Math.round(elapsedMs * 1000);
    expect(elapsed_us).toBeGreaterThan(0);
    test.info().annotations.push({ type: 'pdf-revision', description: JSON.stringify({
      request_id, operation, client, elapsed_us, status: response.status(),
    }) });
  }

  async function savePdf(page: Page, id: string) {
    // Measure the PUT independently of the UI deadline for save acknowledgement.
    const [response] = await Promise.all([
      page.waitForResponse(r => r.request().method() === 'PUT' &&
        r.url().endsWith('/api/v1/files/' + id + '/pdf'), { timeout: 60_000 }),
      page.getByRole('button', { name: 'Save PDF', exact: true }).click(),
    ]);
    await response.finished();
    recordRevision(response, 'browser', response.request().timing().responseEnd);
    expect(response.status(), await response.text()).toBe(200);
    await expect(page.locator('.pdf-message')).toHaveText('PDF saved.');
  }

  test('PDF preview, Chinese annotations, page editing, original download and Writer conversion', { tag: '@package' }, async ({ page, request, browserName, browser }, testInfo) => {
    const errors: string[] = [];
    page.on('pageerror', error => errors.push(error.message));
    const auth = await account(page, request);
    const original = await sourcePdf();
    const inputPath = testInfo.outputPath('PDF workflow.pdf');
    await writeFile(inputPath, original);
    await page.goto('/files');
    const picker = page.waitForEvent('filechooser');
    await page.getByRole('button', { name: 'Upload', exact: true }).click();
    const uploaded = page.waitForResponse(response => response.url().endsWith('/api/v1/files/upload') && response.request().method() === 'POST');
    await chooseOffice(await picker, inputPath);
    const uploadResponse = await uploaded;
    expect(uploadResponse.status()).toBe(201);
    const file = (await uploadResponse.json()).data;
    let opens = 0;
    const recentUrl = `/api/v1/recent/${file.id}`;
    page.on('request', req => {
      if (req.method() === 'POST' && req.url().endsWith(recentUrl)) opens++;
    });
    const opened = page.waitForResponse(reply => reply.url().endsWith(recentUrl) && reply.request().method() === 'POST');
    await page.getByRole('link', { name: 'PDF workflow.pdf', exact: true }).click();
    await expect(page).toHaveURL(new RegExp(`/pdf/${file.id}$`));
    await expect(page.locator('.textLayer')).toContainText('PDF source first page');
    const run = page.locator('.pdf-text-run').filter({ hasText: 'PDF source first page' }).first();
    await expect(run).toBeVisible();
    await expect.poll(() => run.evaluate(el => getComputedStyle(el).transform)).not.toBe('none');
    expect(await run.evaluate(el => {
      const selection = getSelection()!;
      selection.selectAllChildren(el);
      return selection.toString();
    })).toContain('PDF source first page');
    await expect(page.locator('.pdf-page-count')).toHaveText('/ 2');
    expect((await opened).ok()).toBe(true);
    const initial = await request.get(`/api/v1/files/${file.id}/pdf`, { headers: auth.headers });
    const originalEtag = initial.headers().etag;
    expect(initial.headers()['x-pdf-can-edit']).toBe('true');

    await page.getByRole('searchbox', { name: 'Find in PDF', exact: true }).fill('second');
    await page.getByRole('button', { name: 'Find', exact: true }).click();
    await expect(page.getByRole('spinbutton', { name: 'PDF page number', exact: true })).toHaveValue('2');
    await expect(page.locator('.textLayer')).toContainText('PDF source second page');
    await page.getByRole('textbox', { name: 'Text to add', exact: true }).fill('PDF annotation 中文');
    await page.getByRole('button', { name: 'Add text', exact: true }).click();
    const placements: number[][] = [];
    const place = async (x: number, y: number) => {
      // Resizing can replace the input layer between a layout read and
      // the click. Measure the viewport that actually receives the event.
      const wrap = page.locator('.pdf-page-wrap[data-tool="text"]');
      const measured = await wrap.evaluateHandle(node => {
        const size: number[] = [];
        node.addEventListener('pointerdown', () => {
          const { width, height } = node.getBoundingClientRect();
          size.push(width, height);
        }, { capture: true, once: true });
        return size;
      });
      await wrap.locator('.pdf-input-layer').click({ position: { x, y } });
      const size = await measured.jsonValue();
      await measured.dispose();
      expect(size).toHaveLength(2);
      placements.push([x, y, ...size]);
    };
    await place(70, 150);
    await expect(page.locator('.textLayer')).toContainText('PDF annotation 中文', { timeout: 30_000 });
    await page.getByRole('button', { name: 'Rotate right', exact: true }).click();
    await savePdf(page, file.id);
    let current = await request.get(`/api/v1/files/${file.id}/pdf`, { headers: auth.headers });
    expect(current.headers().etag).not.toBe(originalEtag);
    let parsed = await PDFDocument.load(await current.body());
    expect(parsed.getPage(1).getRotation().angle).toBe(90);

    await page.getByRole('button', { name: 'Move page earlier', exact: true }).click();
    await expect(page.getByRole('spinbutton', { name: 'PDF page number', exact: true })).toHaveValue('1');
    await page.getByRole('button', { name: 'Delete page', exact: true }).click();
    await expect(page.locator('.pdf-page-count')).toHaveText('/ 1');
    await page.getByRole('button', { name: 'Undo', exact: true }).click();
    await expect(page.locator('.pdf-page-count')).toHaveText('/ 2');
    await page.getByRole('button', { name: 'Redo', exact: true }).click();
    await expect(page.locator('.pdf-page-count')).toHaveText('/ 1');
    await page.getByRole('button', { name: 'Undo', exact: true }).click();
    await expect(page.locator('.pdf-page-count')).toHaveText('/ 2');
    await savePdf(page, file.id);
    expect(opens).toBe(1);
    await page.reload();
    await expect(page.locator('.textLayer')).toContainText('PDF annotation 中文');
    current = await request.get(`/api/v1/files/${file.id}/pdf`, { headers: auth.headers });
    parsed = await PDFDocument.load(await current.body());
    expect(parsed.getPageCount()).toBe(2);
    expect(parsed.getPage(0).getRotation().angle).toBe(90);
    const firstFontBytes = (await current.body()).length;
    await page.getByRole('textbox', { name: 'Text to add', exact: true }).fill('再次批注');
    await page.getByRole('button', { name: 'Add text', exact: true }).click();
    await place(110, 210);
    await expect(page.locator('.textLayer')).toContainText('再次批注', { timeout: 30_000 });
    await savePdf(page, file.id);
    const secondFontBytes = await (await request.get(`/api/v1/files/${file.id}/pdf`, { headers: auth.headers })).body();
    expect(secondFontBytes.length).toBeLessThan(firstFontBytes + 512 * 1024);
    await testInfo.attach('source.pdf', { body: original, contentType: 'application/pdf' });
    await testInfo.attach('reordered.pdf', { body: secondFontBytes, contentType: 'application/pdf' });
    await testInfo.attach('browser-pdf-edit.json', { body: JSON.stringify({
      result: 'passed', browser: browserName, browser_version: browser.version(), placements,
    }), contentType: 'application/json' });
    const downloaded = page.waitForEvent('download');
    await page.getByRole('button', { name: 'Download original', exact: true }).click();
    expect(await readFile((await (await downloaded).path())!)).toEqual(original);
    await page.screenshot({ path: testInfo.outputPath('pdf-edited-and-reopened.png') });
    await page.getByRole('button', { name: 'Convert to Writer', exact: true }).click();
    await expect(page).toHaveURL(/\/writer\//, { timeout: 30_000 });
    const body = page.getByRole('textbox', { name: 'Document body', exact: true });
    await expect(body).toContainText('PDF annotation 中文');
    await expect(body).toContainText('再次批注');
    await expect(body).toContainText('PDF source first page');
    await expect(body).toContainText('PDF source second page');
    expect(await (await request.get(`/api/v1/files/${file.id}/pdf?version=0`, { headers: auth.headers })).body()).toEqual(original);
    expect(errors).toEqual([]);
  });

  async function openHistory(page: Page, request: APIRequestContext, name: string) {
    const auth = await account(page, request);
    const original = await sourcePdf();
    await attachHistory('source.pdf', original);
    const file = await upload(request, auth.headers, original, name);
    await page.goto('/pdf/' + file.id);
    const button = (label: string) => page.getByRole('button', { name: label, exact: true });
    const text = page.locator('.textLayer');
    await expect(text).toContainText('first page', { timeout: 30_000 });
    const read = async (suffix = '') => {
      const response = await request.get('/api/v1/files/' + file.id + '/pdf' + suffix, { headers: auth.headers });
      expect(response.status()).toBe(200);
      return response.body();
    };
    const save = async () => {
      await savePdf(page, file.id);
      return read();
    };
    return { original, button, text, read, save };
  }

  async function attachHistory(name: string, body: Buffer) {
    await test.info().attach(name, { body, contentType: 'application/pdf' });
  }

  test('PDF history reuses the reader and saves the restored page order', async ({ page, request }) => {
    const workers: string[] = [];
    page.on('worker', worker => {
      if (worker.url().endsWith('/pdf-worker.js')) workers.push(worker.url());
    });
    const { original, button, read, save } = await openHistory(page, request, 'page-history.pdf');
    const check = async (count: number, text: string) => {
      await expect(page.locator('.pdf-page-count')).toHaveText('/ ' + count);
      await expect(page.locator('.pdf-page-option')).toHaveCount(count);
      await expect(page.locator('.textLayer')).toContainText(text);
    };
    await button('Next page').click();
    await expect(page.locator('.textLayer')).toContainText('second page');
    await button('Rotate right').click();
    await button('Move page earlier').click();
    await expect(page.locator('.pdf-page-number')).toHaveValue('1');
    await button('Delete page').click();
    await check(1, 'first page');
    for (let i = 0; i < 3; i++) {
      await button('Undo').click();
      await check(2, 'second page');
      await button('Redo').click();
      await check(1, 'first page');
    }
    await button('Undo').click();
    await check(2, 'second page');
    const saved = await save();
    await attachHistory('restored.pdf', saved);
    expect((await PDFDocument.load(saved)).getPages().map(p => p.getRotation().angle)).toEqual([90, 0]);
    await button('Redo').click();
    await check(1, 'first page');
    await expect(button('Save PDF')).toBeEnabled();
    await button('Undo').click();
    await check(2, 'second page');
    await expect(page.locator('.pdf-save-status')).toHaveText('All changes saved');
    await expect(button('Save PDF')).toBeDisabled();
    expect(await read('?version=0')).toEqual(original);
    expect(workers).toHaveLength(1);
    await page.reload();
    await expect(page.locator('.textLayer')).toContainText('second page', { timeout: 30_000 });
    await button('Next page').click();
    await check(2, 'first page');
  });

  test('PDF history retains redo after a failed parse and discards it on a new edit', async ({ page, request }) => {
    const { button, text, save } = await openHistory(page, request, 'page-parse.pdf');
    await button('Delete page').click();
    await expect(text).toContainText('second page');
    await button('Undo').click();
    await expect(text).toContainText('first page');
    await expect(button('Redo')).toBeEnabled();
    // Corrupt one edit response before the worker validates the candidate.
    await page.evaluate(() => {
      const original = Worker.prototype.postMessage;
      Worker.prototype.postMessage = function (message, ...args: any[]) {
        if (message.op === 'open') {
          Worker.prototype.postMessage = original;
          message.bytes = new Uint8Array([1, 2, 3]);
        }
        return Reflect.apply(original, this, [message, ...args]);
      };
    });
    await button('Rotate right').click();
    await expect(page.locator('.pdf-message.error')).toBeVisible();
    await expect(page.locator('.pdf-page-count')).toHaveText('/ 2');
    await expect(text).toContainText('first page');
    await expect(button('Save PDF')).toBeDisabled();
    await expect(button('Undo')).toBeDisabled();
    await button('Redo').click();
    await expect(text).toContainText('second page');
    await button('Undo').click();
    await expect(text).toContainText('first page');
    await button('Rotate right').click();
    await expect(button('Save PDF')).toBeEnabled();
    await expect(button('Redo')).toBeDisabled();
    const saved = await save();
    await attachHistory('branch.pdf', saved);
    expect((await PDFDocument.load(saved)).getPages().map(p => p.getRotation().angle)).toEqual([90, 0]);
  });

  test('PDF history remains coherent when the restored page cannot be painted', async ({ page, request }) => {
    const { button, original } = await openHistory(page, request, 'page-paint.pdf');
    await button('Delete page').click();
    await expect(page.locator('.textLayer')).toContainText('second page');
    await expect(button('Undo')).toBeEnabled();
    await page.evaluate(() => {
      const proto = HTMLCanvasElement.prototype;
      const original = proto.getContext;
      proto.getContext = new Proxy(original, {
        apply(target, canvas, args) {
          if (canvas.closest('.pdf-page-wrap')) {
            proto.getContext = original;
            throw new Error('Test preview failure');
          }
          return Reflect.apply(target, canvas, args);
        },
      });
    });
    await button('Undo').click();
    await expect(page.locator('.pdf-message')).toHaveText('Test preview failure');
    await expect(page.locator('.pdf-page-count')).toHaveText('/ 2');
    await expect(button('Undo')).toBeDisabled();
    await expect(button('Redo')).toBeEnabled();
    await expect(button('Save PDF')).toBeDisabled();
    const pending = page.waitForEvent('download');
    await button('Download PDF').click();
    const bytes = await readFile(await (await pending).path());
    await attachHistory('download.pdf', bytes);
    expect(bytes).toEqual(original);
    await button('Redo').click();
    await expect(page.locator('.pdf-page-count')).toHaveText('/ 1');
    await expect(page.locator('.textLayer')).toContainText('second page');
    await expect(page.locator('.pdf-message')).toBeHidden();
  });

  test('PDF saves enforce permissions and ETag conflicts without losing the original', async ({ page, request }) => {
    const auth = await account(page, request);
    const original = await sourcePdf();
    await test.info().attach('generated-source.pdf', {body:original,contentType:'application/pdf'});
    const file = await upload(request, auth.headers, original, 'CAS.pdf');
    const path = `/api/v1/files/${file.id}/pdf`;
    const source = await request.get(path, { headers: auth.headers });
    const etag = source.headers().etag;
    const other = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Test@12345');
    const unauthorized = { Authorization: `Bearer ${other.token}` };
    expect((await request.get(path, { headers: unauthorized })).status()).toBe(404);
    async function revise(url: string, headers: Record<string, string>, data: Buffer | { expected_etag: string, version_number: number }) {
      const start = performance.now();
      const response = Buffer.isBuffer(data)
        ? await request.put(url, { headers: { ...headers, 'Content-Type': 'application/pdf' }, data })
        : await request.post(url + '/restore', { headers, data });
      recordRevision(response, 'api', performance.now() - start);
      return response;
    }
    const matching = { ...auth.headers, 'If-Match': etag };
    expect((await revise(path, { ...unauthorized, 'If-Match': etag }, original)).status()).toBe(404);
    expect((await request.post(`${path}/convert`, { headers: unauthorized, data: { expected_etag: etag } })).status()).toBe(404);
    expect((await revise(path, auth.headers, original)).status()).toBe(400);
    expect((await revise(path, matching, Buffer.from('not a PDF'))).status()).toBe(400);
    const changed = await PDFDocument.load(original);
    changed.getPage(0).setRotation(degrees(90));
    const bytes = Buffer.from(await changed.save());
    const results = await Promise.all([0, 1].map(() => revise(path, matching, bytes)));
    expect(results.map(result => result.status()).sort()).toEqual([200, 409]);
    async function checkVersion(version: number, expected: Buffer, current = false) {
      const result = await request.get(current ? path : path + '?version=' + version, { headers: auth.headers });
      expect(result.status()).toBe(200);
      expect(result.headers()['x-pdf-version']).toBe(String(version));
      expect(await result.body()).toEqual(expected);
      return result.headers().etag;
    }
    const currentEtag = await checkVersion(1, bytes, true);
    expect(currentEtag).not.toBe(etag);
    for (const [version_number, status] of [[-1, 400], [2, 404]]) {
      const rejected = await revise(path, auth.headers, { version_number, expected_etag: currentEtag });
      expect(rejected.status()).toBe(status);
    }
    const stale = await revise(path, matching, original);
    expect(stale.status()).toBe(409);
    expect(await checkVersion(1, bytes, true)).toBe(currentEtag);
    const restored = await revise(path, auth.headers, { version_number: 0, expected_etag: currentEtag });
    expect(restored.status(), await restored.text()).toBe(200);
    expect((await restored.json()).data.version_number).toBe(2);
    expect(await checkVersion(2, original, true)).toBe(etag);
    expect((await revise(path, auth.headers, { version_number: 0, expected_etag: currentEtag })).status()).toBe(409);

    // A restore competes for the same next version as a regular edit.
    changed.getPage(0).setRotation(degrees(180));
    const alternative = Buffer.from(await changed.save());
    const [edit, restore] = await Promise.all([
      revise(path, matching, alternative),
      revise(path, auth.headers, { version_number: 1, expected_etag: etag }),
    ]);
    expect([edit.status(), restore.status()].sort()).toEqual([200, 409]);
    const winner = edit.ok() ? alternative : bytes;
    const finalTag = await checkVersion(3, winner, true);
    for (const [version, expected] of [original, bytes, original, winner].entries()) {
      const tag = await checkVersion(version, expected);
      expect(tag).toBe([etag, currentEtag, etag, finalTag][version]);
    }
    expect((await request.get(path + '?version=4', { headers: auth.headers })).status()).toBe(404);
    const roomResponse = await request.post('/api/v1/rooms', { headers: auth.headers, data: { name: 'PDF read-only room' } });
    expect(roomResponse.status()).toBe(201);
    const room = (await roomResponse.json()).data;
    expect((await request.post(`/api/v1/rooms/${room.id}/members`, { headers: auth.headers, data: { user_id: other.userId, role: 'viewer' } })).status()).toBe(201);
    const folderResponse = await request.post('/api/v1/folders', { headers: auth.headers, data: { name: 'Shared PDFs', room_id: room.id } });
    expect(folderResponse.status()).toBe(201);
    const shared = await upload(request, auth.headers, original, 'Shared PDF.pdf', (await folderResponse.json()).data.id);
    const sharedPath = `/api/v1/files/${shared.id}/pdf`;
    const viewed = await request.get(sharedPath, { headers: unauthorized });
    expect(viewed.status()).toBe(200);
    expect(viewed.headers()['x-pdf-can-edit']).toBe('false');
    expect((await revise(sharedPath, { ...unauthorized, 'If-Match': viewed.headers().etag }, bytes)).status()).toBe(403);
    expect((await revise(sharedPath, unauthorized, { expected_etag: viewed.headers().etag, version_number: 0 })).status()).toBe(403);
    const privateCopy = await request.post(`${sharedPath}/convert`, { headers: unauthorized, data: { expected_etag: viewed.headers().etag } });
    expect(privateCopy.status(), await privateCopy.text()).toBe(201);
    const copyId = (await privateCopy.json()).data.document_id;
    expect((await request.get(`/api/v1/documents/${copyId}`, { headers: auth.headers })).status()).toBe(404);
    expect((await request.get(`/api/v1/documents/${copyId}`, { headers: unauthorized })).status()).toBe(200);
  });

  test('password-protected PDF can be read while editing remains disabled', async ({ page, request }) => {
    const auth = await account(page, request);
    const bytes = await readFile(resolve(__dirname, '../../crates/export/tests/fixtures/password-reader.pdf'));
    const file = await upload(request, auth.headers, bytes, 'Password reader.pdf');
    const response = await request.get(`/api/v1/files/${file.id}/pdf`, { headers: auth.headers });
    expect(response.status(), await response.text()).toBe(200);
    expect(response.headers()['x-pdf-encrypted']).toBe('true');
    await page.goto(`/pdf/${file.id}`);
    await expect(page.getByLabel('PDF password', { exact: true })).toBeVisible();
    const history = () => request.get('/api/v1/recent', { headers: auth.headers });
    expect((await (await history()).json()).data).toEqual([]);
    await page.getByLabel('PDF password', { exact: true }).fill('reader123');
    const opened = page.waitForResponse(reply =>
      reply.request().method() === 'POST' && reply.url().endsWith('/api/v1/recent/' + file.id));
    await page.getByRole('button', { name: 'Unlock PDF', exact: true }).click();
    await expect(page.locator('.textLayer')).toContainText('Password protected PDF reader');
    await expect(page.getByRole('button', { name: 'Add text', exact: true })).toBeDisabled();
    await expect(page.getByRole('button', { name: 'Save PDF', exact: true })).toBeDisabled();
    await expect(page.getByRole('button', { name: 'Convert to Writer', exact: true })).toBeDisabled();
    expect((await opened).ok()).toBe(true);
    await page.goto('/dashboard');
    await expect(page.getByRole('link', { name: 'Password reader.pdf', exact: true }))
      .toHaveAttribute('href', '/pdf/' + file.id);
    await expect(page.locator('.activity-item')).toContainText('You opened Password reader.pdf');
  });

  test('PDF background conversion exports DOCX and preserves original PDF bytes', async ({ page, request }) => {
    const auth = await account(page, request);
    const original = await sourcePdf();
    await test.info().attach('generated-source.pdf', {body:original,contentType:'application/pdf'});
    const file = await upload(request, auth.headers, original, 'Background source.pdf');
    for (const target_format of ['docx', 'pdf']) {
      const created = await request.post('/api/v1/convert', { headers: auth.headers, data: { file_id: file.id, target_format } });
      expect(created.status(), await created.text()).toBe(201);
      const job = (await created.json()).data;
      await expect.poll(async () => (await (await request.get(`/api/v1/convert/${job.id}`, { headers: auth.headers })).json()).data.status, { timeout: 30_000 }).toBe('completed');
      const downloaded = await request.get(`/api/v1/convert/${job.id}/download`, { headers: auth.headers });
      expect(downloaded.status()).toBe(200);
      const bytes = await downloaded.body();
      if (target_format === 'pdf') expect(bytes).toEqual(original);
      else {
        expect(downloaded.headers()['content-disposition']).toContain('.docx');
        expect(bytes.subarray(0, 4)).toEqual(Buffer.from([0x50, 0x4b, 0x03, 0x04]));
        expect(bytes.includes(Buffer.from('word/document.xml'))).toBe(true);
      }
    }
  });

  test('all four editors export real PDFs and Chinese text converts back to Writer', async ({ page, request, browserName, browser }, testInfo) => {
    const auth = await account(page, request);
    const image = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4//8/AAX+Av4N70a4AAAAAElFTkSuQmCC';
    for (const kind of ['writer', 'calc', 'slides', 'whiteboard'] as const) {
      const { response, body } = await createDocument(request, auth.token, `PDF ${kind}`, kind);
      expect(response.status()).toBe(201);
      const document = body.data;
      const content = document.content;
      const text = `PDF ${kind} 中文导出`;
      if (kind === 'writer') {
        content.body = [{ type: 'Paragraph', id: '11111111-1111-4111-8111-111111111111', runs: [{ text, font_size: 16 }], alignment: 'Left', spacing: { before: 0, after: 8, line_height: 1.5 } }, { type: 'PageBreak' }, { type: 'Paragraph', id: '11111111-1111-4111-8111-111111111112', runs: [{ text: 'Writer second page' }], alignment: 'Left', spacing: { before: 0, after: 0, line_height: 1 } }];
      } else if (kind === 'slides') {
        content.metadata.slide_width = 1280; content.metadata.slide_height = 720;
        content.slides = [0, 1].map(index => ({ id: `22222222-2222-4222-8222-22222222222${index}`, layout: 'Blank', notes: '', background: { Solid: index ? '#F3F4F6' : '#172554' }, animations: [], transition: null, elements: [
          { type: 'TextBox', id: `33333333-3333-4333-8333-33333333333${index}`, x: 100, y: 100, width: 1000, height: 100, rotation: 0, padding: 0, border: null, background_color: null, content: [{ text: index ? 'Second slide' : text, font_size: 32, bold: false, italic: false, underline: false, strikethrough: false, color: index ? '#111827' : '#FFFFFF' }] },
          { type: 'Image', id: `44444444-4444-4444-8444-44444444444${index}`, x: 100, y: 250, width: 200, height: 100, rotation: 0, url: image, alt_text: 'PDF image', crop: null },
        ] }));
      } else if (kind === 'whiteboard') {
        content.layers[0].elements = [{ type: 'Text', id: '55555555-5555-4555-8555-555555555555', x: 80, y: 80, text, font_size: 28, font_family: 'Arial', color: '#172554', bold: false, italic: false }];
      } else {
        content.sheets[0].column_widths = { 0: 240 };
        content.sheets[0].cells = [[{ row: 0, col: 0 }, { value: { type: 'Text', value: text } }], [{ row: 1, col: 0 }, { value: { type: 'Number', value: 42 } }]];
      }
      const saved = await request.put(`/api/v1/documents/${document.id}`, { headers: auth.headers, data: { content, expected_version: 1 } });
      expect(saved.status(), await saved.text()).toBe(200);
      const exported = await request.post(`/api/v1/documents/${document.id}/export/pdf`, { headers: auth.headers, timeout: 60_000 });
      expect(exported.status(), await exported.text()).toBe(200);
      expect(exported.headers()['content-type']).toContain('application/pdf');
      const bytes = await exported.body();
      expect(bytes.subarray(0, 5).toString()).toBe('%PDF-');
      await writeFile(testInfo.outputPath(kind + '.pdf'), bytes);
      await testInfo.attach(kind + '.pdf', { body: bytes, contentType: 'application/pdf' });
      const parsed = await PDFDocument.load(bytes);
      expect(parsed.getPageCount()).toBe(kind === 'slides' || kind === 'writer' ? 2 : 1);
      const file = await upload(request, auth.headers, bytes, `${kind}-export.pdf`);
      const preview = await request.get(`/api/v1/files/${file.id}/pdf`, { headers: auth.headers });
      expect(preview.status(), await preview.text()).toBe(200);
      const converted = await request.post(`/api/v1/files/${file.id}/pdf/convert`, { headers: auth.headers, data: { expected_etag: preview.headers().etag } });
      expect(converted.status(), await converted.text()).toBe(201);
      const writer = (await (await request.get(`/api/v1/documents/${(await converted.json()).data.document_id}`, { headers: auth.headers })).json()).data;
      const extracted = writer.content.body.flatMap((block: any) => block.runs?.map((run: any) => run.text) || []).join('');
      expect(extracted.replace(/\s/g, '')).toContain(text.replace(/\s/g, ''));
      if (kind === 'slides') {
        await page.goto(`/pdf/${file.id}`);
        await expect(page.locator('.textLayer')).toContainText(text);
        await page.screenshot({ path: testInfo.outputPath('slides-exported-pdf.png') });
      }
    }
    const python = process.platform === 'win32' ? 'python' : 'python3';
    const evidence = JSON.parse(execFileSync(python, [resolve(__dirname, 'verify_pdf_exports.py'), testInfo.outputDir],
      { encoding: 'utf8' }));
    expect(evidence.result).toBe('passed');
    await testInfo.attach('pdf-evidence.json', {
      body: JSON.stringify({ ...evidence, browser: browserName, browser_version: browser.version() }),
      contentType: 'application/json',
    });
  });

  for (const [filename, evidence, first, last, count] of [
    ['mixed-chinese.pdf', 'browser-ocr.json', 'Native start 01234', 'Native end 09012', 5],
    ['layered-chinese.pdf', 'browser-layered.json', 'Invoice 00041', 'Footer 00042', 2],
  ] as const) {
    test('PDF mixed Chinese scans keep native text and Writer page order ' + filename, async ({ page, request, browser, browserName }, info) => {
      const auth = await account(page, request);
      const original = await readFile(resolve(__dirname, '../../crates/export/tests/fixtures', filename));
      const file = await upload(request, auth.headers, original, filename);
      const path = '/api/v1/files/' + file.id + '/pdf';
      const preview = await request.get(path, { headers: auth.headers });
      expect(preview.status()).toBe(200);
      await page.goto('/pdf/' + file.id);
      await expect(page.locator('.textLayer')).toContainText(first);
      // Capture the conversion before the navigation releases the response body.
      let result!: { document_id: string, page_count: number, warnings: string[] };
      await page.route('**' + path + '/convert', async route => {
        const response = await route.fetch();
        if (response.status() === 201) result = (await response.json()).data;
        await route.fulfill({ response });
      });
      const pending = page.waitForResponse(r => r.url().endsWith(path + '/convert') && r.request().method() === 'POST',
        { timeout: 120_000 });
      await page.getByRole('button', { name: 'Convert to Writer', exact: true }).click();
      const response = await pending;
      expect(response.status()).toBe(201);
      const { ocr_pages: pages, expected_etag: etag } = response.request().postDataJSON();
      expect(etag).toBe(preview.headers().etag);
      expect(result.page_count).toBe(count);
      expect(pages).toHaveLength(count);
      expect(result.warnings.join(' ')).toContain('OCR');
      await expect(page).toHaveURL(new RegExp('/writer/' + result.document_id + '$'));
      await expect(page.getByRole('textbox', { name: 'Document body', exact: true })).toContainText(last);
      const writer = await request.get('/api/v1/documents/' + result.document_id, { headers: auth.headers });
      const { body } = (await writer.json()).data.content;
      const source = await request.get(path, { headers: auth.headers });
      expect(source.headers().etag).toBe(etag);
      expect(await source.body()).toEqual(original);
      await info.attach(filename, { body: original, contentType: 'application/pdf' });
      await info.attach('mixed-writer.json', { body: JSON.stringify(body), contentType: 'application/json' });
      const script = await request.get('/assets/pdf-ocr.js');
      expect(script.status()).toBe(200);
      await info.attach(evidence, { body: JSON.stringify({
        script_sha256: createHash('sha256').update(await script.body()).digest('hex'),
        browser: browserName, browser_version: browser.version(), result: 'passed', pages, warnings: result.warnings,
      }), contentType: 'application/json' });
      expect(body.filter((block: any) => block.type === 'PageBreak')).toHaveLength(count - 1);
      if (filename === 'layered-chinese.pdf') {
        expect(pages.map((p: string) => p.replace(/[ \t]/g, ''))).toEqual([
          'Invoice00041\nRepeated123\n今天下午三点开会\nRepeated123\nFooter00041',
          'Invoice00042\n这是一个中文识别测试\nFooter00042',
        ]);
        return;
      }
      expect([pages[0], pages[2], pages[4]]).toEqual(['Native start 01234', 'Native middle 05678', 'Native end 09012']);
      expect(pages[1].replace(/[ \t]/g, '')).toBe('春天的公园里有很多鲜花\n我们一起去图书馆看书');
      expect(pages[3].replace(/[ \t]/g, '')).toBe('这是一个中文识别测试\n今天下午三点开会');
    });
  }

  test('scanned PDF converts with local OCR and keeps the source unchanged', { tag: '@package' }, async ({ page, request }, testInfo) => {
    const auth = await account(page, request);
    const png = await page.evaluate(() => {
      const canvas = document.createElement('canvas'); canvas.width = 1400; canvas.height = 1800;
      const context = canvas.getContext('2d')!; context.fillStyle = '#FFFFFF'; context.fillRect(0, 0, canvas.width, canvas.height);
      context.fillStyle = '#000000'; context.font = 'bold 54px Arial'; context.fillText('SCANNED PDF 2026', 110, 200);
      context.font = '40px Arial'; context.fillText('Review and edit this document.', 110, 310);
      return canvas.toDataURL('image/png').split(',')[1];
    });
    const document = await PDFDocument.create();
    const image = await document.embedPng(Buffer.from(png, 'base64'));
    document.addPage([700, 900]).drawImage(image, { x: 0, y: 0, width: 700, height: 900 });
    const original = Buffer.from(await document.save());
    await test.info().attach('generated-source.pdf', {body:original,contentType:'application/pdf'});
    const file = await upload(request, auth.headers, original, 'Scanned.pdf');
    await page.goto(`/pdf/${file.id}`);
    await expect(page.locator('.pdf-page-count')).toHaveText('/ 1');
    await expect(page.locator('.pdf-page-wrap canvas')).toBeVisible();
    await page.getByRole('button', { name: 'Convert to Writer', exact: true }).click();
    await expect(page.getByRole('button', { name: 'Cancel OCR', exact: true })).toBeVisible();
    await page.getByRole('button', { name: 'Cancel OCR', exact: true }).click();
    await expect(page.locator('.pdf-message')).toContainText('cancelled');
    await expect(page.getByRole('button', { name: 'Convert to Writer', exact: true })).toBeEnabled();
    const converted = page.waitForResponse(response => response.url().endsWith(`/files/${file.id}/pdf/convert`) && response.request().method() === 'POST', { timeout: 120_000 });
    await page.getByRole('button', { name: 'Convert to Writer', exact: true }).click();
    const result = await converted;
    expect(result.status()).toBe(201);
    expect(result.request().postDataJSON().ocr_pages).toHaveLength(1);
    await expect(page).toHaveURL(/\/writer\//, { timeout: 120_000 });
    await expect(page.getByRole('textbox', { name: 'Document body', exact: true })).toContainText('SCANNED PDF 2026');
    await page.screenshot({ path: testInfo.outputPath('scanned-pdf-converted-to-writer.png') });
    expect(await (await request.get(`/api/v1/files/${file.id}/pdf`, { headers: auth.headers })).body()).toEqual(original);
  });
});
