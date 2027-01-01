import { randomUUID } from 'node:crypto';
import { expect, test } from '@playwright/test';
import { authHeaders, createDocument, createFolder, registerUser, uniqueEmail, uniqueUsername } from './helpers';

test('directory pagination and global body search preserve navigation @ui', async ({ page, request }) => {
  test.setTimeout(90_000);
  const actor = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Test@12345');
  const headers = authHeaders(actor.token);
  const user = (await (await request.get('/api/v1/auth/me', { headers })).json()).data;
  await page.addInitScript(({token, user}) => {
    localStorage.setItem('syntra.auth', JSON.stringify({token,user}));
    localStorage.setItem('locale','en');
  }, {token:actor.token,user});
  const folder = (await createFolder(request,actor.token,'Archive')).body.data;
  for (let i = 0; i < 51; i++) {
    const result = await createDocument(request,actor.token,'Memo '+String(i).padStart(2,'0'),'writer');
    expect(result.response.ok()).toBeTruthy();
  }
  const nested = (await createDocument(request,actor.token,'Memo 50','writer',folder.id)).body.data;
  const saved = await request.put('/api/v1/documents/'+nested.id,{headers,data:{
    expected_version: nested.version, content: { ...nested.content, body: [{
      type: 'Paragraph', id: randomUUID(), alignment: 'Left',
      spacing: { before: 0, after: 8, line_height: 1.15 }, runs:[{text:'needle '},{text:'春天'}]}]}
  }});
  expect(saved.status(), await saved.text()).toBe(200);
  await page.goto('/files');
  await page.getByRole('button',{name:'Next page'}).click();
  await expect(page.locator('.file-name').filter({hasText:/^Memo 50$/})).toBeVisible();
  await expect(page).toHaveURL(/page=2/);
  await page.locator('.file-card-body').filter({hasText:'Memo 50'}).click();
  await page.goBack();
  await expect(page.locator('.file-name').filter({hasText:/^Memo 50$/})).toBeVisible();
  await page.getByRole('button',{name:'Previous page'}).click();
  await page.getByPlaceholder('Search files...').fill('Memo 50');
  await expect(page.locator('.file-name')).toHaveCount(1);
  await expect(page.locator('.file-name')).toHaveText('Memo 50');
  await page.getByPlaceholder('Search documents...').fill('Memo 50');
  await page.getByPlaceholder('Search documents...').press('Enter');
  await expect(page.locator('.search-result')).toHaveCount(2);
  await page.getByPlaceholder('Search documents...').fill('needle 春天');
  await page.getByPlaceholder('Search documents...').press('Enter');
  await expect(page.locator('.search-result')).toHaveCount(1);
  await expect(page.locator('.search-result')).toContainText('needle 春天');
  await page.getByRole('link',{name:'Memo 50'}).click();
  await expect(page).toHaveURL(new RegExp('/writer/'+nested.id));
  await page.goBack();
  await expect(page.getByPlaceholder('Search documents...')).toHaveValue('needle 春天');
  await expect(page.locator('.search-result')).toHaveCount(1);
});
