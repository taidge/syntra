import { expect, test, type APIRequestContext, type Page } from '@playwright/test';
import { authHeaders, createDocument, registerUser, uniqueEmail, uniqueUsername } from './helpers';

async function account(request: APIRequestContext, page?: Page) {
  const auth = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Dashboard@12345');
  const headers = authHeaders(auth.token);
  if (page) {
    const user = (await (await request.get('/api/v1/auth/me', { headers })).json()).data;
    await page.addInitScript(session => {
      localStorage.setItem('syntra.auth', JSON.stringify(session));
      localStorage.setItem('locale', 'en');
    }, { token: auth.token, user });
  }
  return { ...auth, headers };
}

test.describe('Dashboard workflows with a failed request @ui', () => {
  test.use({ serviceWorkers: 'block' });

  test('retries a failed template listing and shows the empty state', async ({ page, request }) => {
    await account(request, page);
    let listRequests = 0;
    page.on('request', req => {
      if (req.method() === 'GET' && new URL(req.url()).pathname === '/api/v1/templates') listRequests++;
    });
    await page.route(url => url.pathname === '/api/v1/templates' && url.searchParams.get('view') === 'summary', route => route.fulfill({
      status: 503, contentType: 'application/json',
      body: JSON.stringify({ success: false, error: { message: 'Temporarily unavailable' } }),
    }), { times: 1 });
    await page.goto('/dashboard');
    await expect(page.locator('.recent-documents')).toContainText('No recent documents yet.');
    expect(listRequests).toBe(0);
    await page.getByRole('button', { name: 'From Template', exact: true }).click();
    const dialog = page.getByRole('dialog');
    const retry = dialog.getByRole('button', { name: 'Retry', exact: true });
    await expect(retry).toBeVisible();
    expect(listRequests).toBe(1);
    await retry.click();
    await expect(dialog).toContainText('No templates are available.');
    expect(listRequests).toBe(2);
    await dialog.getByRole('button', { name: 'Close', exact: true }).click();
    await expect(dialog).toBeHidden();
    await expect(page).toHaveURL(/\/dashboard$/);
    await page.getByRole('button', { name: 'From Template', exact: true }).click();
    await expect(dialog).toContainText('No templates are available.');
    expect(listRequests).toBe(3);
  });
});

test.describe('Dashboard workflows @ui', () => {
  test('reopening a read-only file reorders personal history, revocation and clearing update the dashboard', async ({ page, request }) => {
    const owner = await account(request);
    const reader = await account(request, page);
    const shared = await createDocument(request, owner.token, 'Shared minutes', 'writer');
    const sheet = await createDocument(request, reader.token, 'My estimates', 'calc');
    expect(shared.response.status()).toBe(201);
    expect(sheet.response.status()).toBe(201);
    const grant = await request.post('/api/v1/shares', {
      headers: owner.headers,
      data: { file_id: shared.body.data.file_id, shared_with_user_id: reader.userId, permission: 'read' },
    });
    expect(grant.status()).toBe(201);
    const grantId = (await grant.json()).data.id;

    async function expectOpen(fileId: string, open: () => Promise<unknown>) {
      const [recorded] = await Promise.all([
        page.waitForResponse(response => response.url().endsWith('/api/v1/recent/' + fileId)
          && response.request().method() === 'POST'),
        open(),
      ]);
      expect(recorded.ok()).toBe(true);
    }

    await expectOpen(shared.body.data.file_id, () => page.goto('/writer/' + shared.body.data.id));
    await expectOpen(sheet.body.data.file_id, () => page.goto('/calc/' + sheet.body.data.id));
    await page.goto('/dashboard');
    const cards = page.locator('.recent-documents .doc-card h4');
    await expect(cards).toHaveText(['My estimates', 'Shared minutes']);
    const sharedLink = page.getByRole('link', { name: 'Shared minutes', exact: true });
    await expectOpen(shared.body.data.file_id, () => sharedLink.click());
    await expect(page.locator('.editor-title')).toHaveText('Shared minutes');
    await page.goto('/dashboard');
    await expect(cards).toHaveText(['Shared minutes', 'My estimates']);
    await expect(page.locator('.activity-item').first()).toContainText('You opened Shared minutes');
    const ownerHistory = await request.get('/api/v1/recent', { headers: owner.headers });
    expect((await ownerHistory.json()).data).toEqual([]);

    const revoked = await request.delete('/api/v1/shares/' + grantId, { headers: owner.headers });
    expect(revoked.ok()).toBe(true);
    await page.reload();
    await expect(cards).toHaveText(['My estimates']);
    await page.getByRole('button', { name: 'Clear history', exact: true }).click();
    await expect(page.locator('.recent-documents')).toContainText('No recent documents yet.');
    await expect(page.locator('.activity-feed')).toContainText('No recent activity yet.');
    await page.reload();
    await expect(page.locator('.recent-documents')).toContainText('No recent documents yet.');
  });

  test('creates, opens and edits an independent Writer document from a template', async ({ page, request }) => {
    const actor = await account(request, page);
    const { headers } = actor;
    const source = await createDocument(request, actor.token, 'Template source', 'writer');
    expect(source.response.status()).toBe(201);
    const content = source.body.data.content;
    const marker = 'Agenda item from the original template';
    content.body = [{
      type: 'Paragraph', id: 'fd645c22-0f37-4d0b-a17f-19bec6e6c241',
      alignment: 'Left', spacing: { before: 0, after: 8, line_height: 1.15 },
      runs: [{ text: marker, bold: false, italic: false, underline: false, strikethrough: false,
        font_family: 'Arial', font_size: 12, color: '#000000', background_color: null,
        link: null, superscript: false, subscript: false }],
    }];
    const created = await request.post('/api/v1/templates', {
      headers, data: { name: 'Team agenda', document_type: 'writer', content },
    });
    expect(created.status()).toBe(201);
    const templateId = (await created.json()).data.id;
    const storageUsed = async () => (await (await request.get('/api/v1/auth/me', { headers })).json()).data.storage_used;
    const usageBefore = await storageUsed();

    await page.goto('/dashboard');
    const [catalog] = await Promise.all([
      page.waitForResponse(response => {
        const url = new URL(response.url());
        return url.pathname === '/api/v1/templates' && url.searchParams.get('view') === 'summary';
      }),
      page.getByRole('button', { name: 'From Template', exact: true }).click(),
    ]);
    expect(catalog.ok()).toBe(true);
    const entries = (await catalog.json()).data;
    expect(entries.find((item: { id: string }) => item.id === templateId)).toEqual({
      id: templateId, name: 'Team agenda', description: null, document_type: 'writer',
    });
    const dialog = page.getByRole('dialog');
    await dialog.getByRole('combobox', { name: 'Template', exact: true }).selectOption(templateId);
    await dialog.getByRole('textbox', { name: 'Document name', exact: true }).fill('Friday agenda');
    const [creation] = await Promise.all([
      page.waitForResponse(response => response.url().endsWith('/templates/' + templateId + '/create-document')
        && response.request().method() === 'POST'),
      dialog.getByRole('button', { name: 'Create and open', exact: true }).click(),
    ]);
    expect(creation.status()).toBe(201);
    await expect(page).toHaveURL(/\/writer\/[\da-f-]+$/);
    const copyId = new URL(page.url()).pathname.split('/').pop();
    const persisted = await request.get('/api/v1/documents/' + copyId, { headers });
    expect(persisted.ok()).toBe(true);
    const copy = (await persisted.json()).data;
    expect(copy.id).toBe(copyId);
    expect(copy.id).not.toBe(source.body.data.id);
    expect(copy.content.id).toMatch(/^[a-f0-9]{8}-(?:[a-f0-9]{4}-){3}[a-f0-9]{12}$/);
    expect(copy.content.id).not.toBe(content.id);
    expect(copy.content).toEqual({ ...content, id: copy.content.id });
    await expect(page.locator('.editor-title')).toHaveText('Friday agenda');
    const editor = page.getByRole('textbox', { name: 'Document body', exact: true });
    await expect(editor).toContainText(marker);
    const download = await request.get('/api/v1/files/' + copy.file_id + '/download', { headers });
    expect(download.ok()).toBe(true);
    expect(await download.json()).toEqual(copy.content);
    expect(await storageUsed()).toBe(usageBefore + (await download.body()).length);

    await editor.click();
    await page.keyboard.press('Control+End');
    await page.keyboard.type(' - copy only');
    await page.keyboard.press('Control+s');
    await expect.poll(async () => {
      const saved = await request.get('/api/v1/documents/' + copy.id, { headers });
      return (await saved.json()).data.content.body;
    }).toEqual(expect.arrayContaining([expect.objectContaining({
      runs: expect.arrayContaining([expect.objectContaining({ text: expect.stringContaining('copy only') })]),
    })]));
    const original = await request.get('/api/v1/templates/' + templateId, { headers });
    expect((await original.json()).data.content).toEqual(content);
  });
});
