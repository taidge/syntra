import { test, expect, Page, Locator, TestInfo } from '@playwright/test';
import { execFileSync } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { readFile } from 'node:fs/promises';
import { join } from 'node:path';
import { AuthUser, authHeaders, createDocument, registerUser, uniqueEmail, uniqueUsername } from './helpers';

test.use({ locale: 'en-US', serviceWorkers: 'block' });
const python = process.platform === 'win32' ? 'python' : 'python3';
const docxTool = join(__dirname, 'writer-revision-docx.py');
const locations = ['body', 'cell 0,0', 'cell 0,1', 'list 0', 'list 1', 'body'];
const importedDate = '2025-03-04T05:06:07Z';

async function signIn(page: Page, auth: AuthUser) {
  await page.addInitScript(auth => {
    localStorage.setItem('locale', 'en');
    localStorage.setItem('syntra.auth', JSON.stringify({ token: auth.token, user: {
      id: auth.userId, username: auth.username, email: auth.email, role: 'editor',
    } }));
  }, auth);
}

async function editEnd(page: Page, run: Locator, key: string) {
  await run.evaluate(element => {
    (element.closest('[contenteditable=true]') as HTMLElement).focus();
    const range = document.createRange();
    range.selectNodeContents(element);
    range.collapse(false);
    const selection = document.getSelection()!;
    selection.removeAllRanges();
    selection.addRange(range);
  });
  if (key === 'Backspace') await page.keyboard.press(key);
  else await page.keyboard.insertText(key);
}

type Change = { kind: string; text: string; author: string; date: string; id: string };
type Paragraph = { location: string; accepted: string; rejected: string; changes: Change[] };
async function exportAndCheck(page: Page, info: TestInfo, author?: string) {
  await page.getByRole('menuitem', { name: 'File', exact: true }).click();
  await page.getByRole('menuitem', { name: 'Export', exact: true }).press('ArrowRight');
  const download = page.waitForEvent('download');
  await page.getByRole('menuitem', { name: 'DOCX', exact: true }).click();
  const path = info.outputPath(author ? 'native-redlines.docx' : 'imported-redlines.docx');
  await (await download).saveAs(path);
  const paragraphs: Paragraph[] = JSON.parse(execFileSync(python, [docxTool, 'inspect'],
    { input: await readFile(path), encoding: 'utf8' }));
  expect(paragraphs.map(p => p.location)).toEqual(locations);
  const finalLine = author ? 'End' : 'End.';
  expect(paragraphs.map(p => p.accepted)).toEqual([author ? 'Review' : 'Review final', 'North+', 'South', 'Milestones', 'Stage!', finalLine]);
  expect(paragraphs.map(p => p.rejected)).toEqual([author ? 'Review' : 'Review draft', 'North', 'SouthX', 'Milestones', 'Stage', finalLine]);
  expect(paragraphs.map(p => p.changes.map(c => [c.kind, c.text, c.author]).sort())).toEqual([
    author ? [] : [['del', 'draft', 'Alex'], ['ins', 'final', 'Blair']],
    [['ins', '+', author || 'Blair']], [['del', 'X', author || 'Alex']], [],
    [['ins', '!', author || 'Blair']], [],
  ]);
  const changes = paragraphs.flatMap(p => p.changes);
  expect(new Set(changes.map(c => c.id)).size).toBe(changes.length);
  for (const change of changes) {
    expect(change.id).toMatch(/^\d+$/);
    expect(Number.isFinite(Date.parse(change.date))).toBe(true);
    if (!author) expect(Date.parse(change.date)).toBe(Date.parse(importedDate));
  }
  await page.getByRole('button', { name: 'Changes', exact: true }).click();
  await expect(page.getByText('Pending tracked changes: ' + changes.length, { exact: true })).toBeVisible();
}

test('Writer native redlines follow edits in two cells and a nested list through reopen and export @ui',
  async ({ page, request }, info) => {
    const auth = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Writer@12345');
    const headers = authHeaders(auth.token);
    const { body } = await createDocument(request, auth.token, 'Nested changes', 'writer');
    const { id, version, content } = body.data;
    const paragraph = (text: string) => ({ type: 'Paragraph', id: randomUUID(), runs: [{ text }],
      alignment: 'Left', indent_level: 0, spacing: { before: 0, after: 8, line_height: 1.15 } });
    content.body = [paragraph('Review'),
      { type: 'Table', id: randomUUID(), column_widths: [120, 120], rows: [{ cells:
        ['North', 'SouthX'].map(text => ({ col_span: 1, row_span: 1, blocks: [paragraph(text)] })) }] },
      { type: 'List', ordered: true, id: randomUUID(), items: [{ runs: [{ text: 'Milestones' }],
        children: [{ runs: [{ text: 'Stage' }], children: [] }] }] }, paragraph('End')];
    const endpoint = '/api/v1/documents/' + id;
    expect((await request.put(endpoint, { headers, data: { expected_version: version, content } })).ok()).toBe(true);
    await signIn(page, auth);
    await page.goto('/writer/' + id);
    const editor = page.getByRole('textbox', { name: 'Document body', exact: true });
    const cells = editor.getByRole('cell');
    const child = editor.locator('li li [data-writer-run]');
    await expect(child).toHaveText('Stage');
    await page.getByRole('button', { name: 'Track changes', exact: true }).click();
    await editEnd(page, cells.nth(0).locator('[data-writer-run]'), '+');
    await editEnd(page, cells.nth(1).locator('[data-writer-run]'), 'Backspace');
    await editEnd(page, child, '!');
    await expect(page.locator('.save-status')).toHaveText('All changes saved');
    await page.reload();
    await expect(cells).toHaveText(['North+', 'South']);
    await expect(child).toHaveText('Stage!');
    await exportAndCheck(page, info, auth.username);
  });

test('Writer imported redlines retain original authors and dates through reopen and export @ui',
  async ({ page, request }, info) => {
    const auth = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Writer@12345');
    const headers = authHeaders(auth.token);
    const bytes = execFileSync(python, [docxTool, 'fixture']);
    const uploaded = await request.post('/api/v1/files/upload', { headers, multipart: { file: {
      name: 'External revisions.docx', mimeType: 'application/vnd.openxmlformats-officedocument.wordprocessingml.document',
      buffer: bytes,
    } } });
    expect(uploaded.status()).toBe(201);
    const id = (await uploaded.json()).data.document_id;
    await signIn(page, auth);
    await page.goto('/files');
    await page.getByRole('link', { name: 'External revisions.docx', exact: true }).click();
    await expect(page).toHaveURL(new RegExp('/writer/' + id + '$'));
    const editor = page.getByRole('textbox', { name: 'Document body', exact: true });
    await expect(editor).toContainText('Milestones');
    const load = async () => (await (await request.get('/api/v1/documents/' + id, { headers })).json()).data;
    const before = await load();
    const last = editor.getByText('End', { exact: true });
    await editEnd(page, last, '.');
    await expect.poll(async () => (await load()).version).toBeGreaterThan(before.version);
    await page.reload();
    await expect(editor.getByText('End.', { exact: true })).toBeVisible();
    await exportAndCheck(page, info);
  });
