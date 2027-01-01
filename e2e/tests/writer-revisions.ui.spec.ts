import { test, postOffice, chooseOffice } from './office-inputs';
import { expect, Page, Locator, TestInfo, APIRequestContext, Browser } from '@playwright/test';
import { execFileSync } from 'node:child_process';
import { createHash, randomUUID } from 'node:crypto';
import { readFile, writeFile } from 'node:fs/promises';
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
  // A tracked edit can replace the next run after the locator resolves.
  // Retry only caret placement. The edit itself must be sent exactly once.
  await expect.poll(() => run.evaluate(element => {
    const editor = element.closest<HTMLElement>('[contenteditable=true]');
    if (!editor || !editor.isConnected) return false;
    editor.focus();
    if (!element.isConnected || document.activeElement !== editor) return false;
    const range = document.createRange();
    range.selectNodeContents(element);
    range.collapse(false);
    const selection = document.getSelection()!;
    selection.removeAllRanges();
    selection.addRange(range);
    return selection.isCollapsed && element.contains(selection.anchorNode);
  })).toBe(true);
  if (key === 'Backspace') await page.keyboard.press(key);
  else await page.keyboard.insertText(key);
}

type Change = { kind: string; text: string; author: string; date: string; id: string };
type Paragraph = { location: string; accepted: string; rejected: string; changes: Change[] };
async function exportDocx(page: Page, info: TestInfo, name: string) {
  await page.getByRole('menuitem', { name: 'File', exact: true }).click();
  await page.getByRole('menuitem', { name: 'Export', exact: true }).press('ArrowRight');
  const download = page.waitForEvent('download');
  await page.getByRole('menuitem', { name: 'DOCX', exact: true }).click();
  const path = info.outputPath(name);
  await (await download).saveAs(path);
  return readFile(path);
}

async function exportAndCheck(page: Page, info: TestInfo, author?: string) {
  const data = await exportDocx(page, info, author ? 'native-redlines.docx' : 'imported-redlines.docx');
  const paragraphs: Paragraph[] = JSON.parse(execFileSync(python, [docxTool, 'inspect'],
    { input: data, encoding: 'utf8' }));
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
      alignment: 'Left', spacing: { before: 0, after: 8, line_height: 1.15 } });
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
    await expect(cells.nth(0)).toHaveText('North+');
    await editEnd(page, cells.nth(1).locator('[data-writer-run]'), 'Backspace');
    await expect(cells.nth(1)).toHaveText('South');
    await editEnd(page, child, '!');
    await expect(child).toHaveText('Stage!');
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
    const uploaded = await postOffice(request, { headers, multipart: { file: {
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

for (const [family, subject, first, initial, comment] of [
  ['writer', 'inline changes', 'Milestones', 5, null],
  ['boundaries', 'paragraph breaks with comments', 'Parent', 6, 'Blair · Across cells'],
  ['transitions', 'breaks between numbered and plain paragraphs', 'Intro', 4, 'Blair · Child to tail'],
  ['edges', 'breaks around table edges', 'Before', 4, 'Alex · Out of table'],
] as const) {
  const inline = family === 'writer';
  test('Writer reviews ' + subject + ' across save, reload and DOCX export @ui',
  async ({ page, request, browser, browserName }, info) => {
    test.setTimeout(120_000);
    const auth = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Writer@12345');
    const headers = authHeaders(auth.token);
    await signIn(page, auth);
    const contentType = 'application/vnd.openxmlformats-officedocument.wordprocessingml.document';
    const source = 'review-' + (inline ? 'mixed' : family) + '.docx';
    const prefix = (inline ? 'review' : family) + '-';
    const buffer = await readFile(join(__dirname, '../../crates/export/tests/fixtures', source));
    const hashes: Record<string, string> = {};
    async function attach(name: string, body: Buffer) {
      hashes[name] = createHash('sha256').update(body).digest('hex');
      await info.attach(name, { body, contentType });
    }
    await attach(source, buffer);
    const editor = page.getByRole('textbox', { name: 'Document body', exact: true });
    const button = (name: string) => page.getByRole('button', { name, exact: true });
    const pending = (n: number) => expect(page.getByText('Pending tracked changes: ' + n, { exact: true })).toBeVisible();
    const mark = (token: string) => page.locator('.writer-revision').filter({ hasText: 'Blair · Insert · ' + token });
    for (const mode of ['partial', 'accepted', 'rejected']) {
      const name = prefix + mode + '.docx';
      const uploaded = await postOffice(request, { headers, multipart: {
        file: { name, mimeType: contentType, buffer },
      } });
      expect(uploaded.status()).toBe(201);
      const id = (await uploaded.json()).data.document_id;
      await page.goto('/writer/' + id);
      await expect(editor).toContainText(first);
      const saved = prefix + 'saved.docx';
      if (mode === 'partial') await attach(saved, await exportDocx(page, info, saved));
      await button('Changes').click();
      await pending(initial);
      if (mode === 'partial' && !inline) {
        await page.locator('.writer-revision').filter({ hasText: 'paragraph break after ' + first })
          .getByRole('button', { name: 'Accept', exact: true }).click();
      } else if (mode === 'partial') {
        await mark('+').getByRole('button', { name: 'Reject', exact: true }).click();
        await pending(4);
        await mark('!').getByRole('button', { name: 'Accept', exact: true }).click();
      } else {
        await button((mode === 'accepted' ? 'Accept' : 'Reject') + ' all tracked changes').click();
      }
      const count = mode === 'partial' ? initial - (inline ? 2 : 1) : 0;
      await pending(count);
      await expect.poll(async () => {
        const response = await request.get('/api/v1/documents/' + id, { headers });
        return (await response.json()).data.content.professional.revisions?.length ?? 0;
      }).toBe(count);
      await page.reload();
      if (family === 'boundaries') {
        await expect(editor).toContainText(mode === 'rejected' ? 'SiblingNext' : 'ParentChild');
        await expect(editor.locator('li li')).toHaveCount(mode === 'rejected' ? 3 : 2);
        const paragraphs = editor.getByRole('cell').locator('p');
        const cells = mode === 'accepted' ? ['NorthEast', 'South', 'West']
          : mode === 'rejected' ? ['North', 'East', 'SouthWest'] : ['North', 'East', 'South', 'West'];
        await expect(paragraphs).toHaveText(cells);
      } else if (family === 'edges') {
        await expect(editor.getByRole('cell')).toHaveText(['East', 'West']);
        await expect(editor.locator('p').filter({ hasText: /^(Before|After|End)/ }))
          .toHaveText(mode === 'rejected' ? ['Before', 'AfterEnd'] : ['Before', 'After', 'End']);
      } else if (family === 'transitions') {
        await expect(editor).toContainText(mode === 'rejected' ? 'LeadSolo' : 'IntroFirst');
        await expect(editor.locator('li')).toHaveCount(4);
        await expect(editor.locator('li li')).toHaveText(mode === 'rejected' ? /ChildTail$/ : /Child$/);
        await expect(editor.locator('li').last()).toHaveText(mode === 'accepted' ? /LastAfter$/ : /Last$/);
      } else {
        await expect(editor).toContainText(mode === 'rejected' ? 'Review draft' : 'Review final');
        await expect(editor.getByRole('cell')).toHaveText([mode === 'accepted' ? 'North+' : 'North',
          mode === 'rejected' ? 'SouthX' : 'South']);
        await expect(editor.locator('li li')).toHaveText(mode === 'rejected' ? /^1\.\s*Stage$/ : /^1\.\s*Stage!$/);
      }
      await button('Changes').click();
      await pending(count);
      if (comment) {
        const comments = page.locator('.writer-comment');
        await expect(comments).toHaveCount(family === 'edges' ? 2 : 4);
        await expect(comments.filter({ hasText: comment })).toBeVisible();
      }
      await attach(name, await exportDocx(page, info, name));
    }
    await info.attach('browser-' + family + '.json', { contentType: 'application/json',
      body: Buffer.from(JSON.stringify({ browser: browserName, browser_version: browser.version(), result: 'passed', hashes })) });
  });
}

async function insertPageBreak(page: Page, editor: Locator, url: string, text: string, offset: number, toolbar: boolean) {
  const run = editor.locator('[data-writer-run]').filter({hasText:text}).first();
  await run.evaluate((element, pos) => {
    element.closest<HTMLElement>('[contenteditable=true]')!.focus();
    document.getSelection()!.collapse(element.firstChild!, pos);
    document.dispatchEvent(new Event('selectionchange'));
  }, offset);
  const pending = page.waitForResponse(r => r.request().method() === 'PUT' &&
    new URL(r.url()).pathname === url && r.request().postData()?.includes('PageBreak') === true);
  await page.getByRole('menuitem', { name: 'Insert', exact:true }).click();
  if (toolbar) {
    await page.getByRole('menuitem', {name:'More insert options…', exact:true}).click();
    await page.getByRole('button', {name:'Insert page break', exact:true}).click();
  } else {
    await page.getByRole('menuitem', {name:'Page break', exact:true}).click();
  }
  expect((await pending).ok()).toBeTruthy();
  await expect(page.locator('.save-status')).toHaveText('All changes saved');
}

const contentType = 'application/vnd.openxmlformats-officedocument.wordprocessingml.document';

async function uploadDocx(request: APIRequestContext, headers: ReturnType<typeof authHeaders>, name: string, buffer: Buffer) {
  const reply = await postOffice(request, { headers, multipart: {
    file: { name, mimeType: contentType, buffer },
  } });
  expect(reply.status()).toBe(201);
  const data = (await reply.json()).data;
  expect(data.document_id, JSON.stringify(data.diagnostics)).toBeTruthy();
  return data.document_id;
}

async function openWriterSample(page: Page, request: APIRequestContext, stem: string) {
  const auth = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Writer@12345');
  const headers = authHeaders(auth.token);
  await signIn(page, auth);
  const name = stem + '.docx';
  const buffer = execFileSync(python, ['-B', '-c',
    "import sys, writer_folios, writer_fonts; name=sys.argv[1]; sys.stdout.buffer.write(writer_fonts.source() if name=='fonts' else writer_folios.source(name))", stem],
    { cwd: join(__dirname, '../../crates/export/tests') });
  const id = await uploadDocx(request, headers, name, buffer);
  const url = '/api/v1/documents/' + id;
  await page.goto('/writer/' + id);
  const editor = page.getByRole('textbox', { name: 'Document body', exact: true });
  return { headers, url, editor };
}

async function sectionHtml(page: Page, request: APIRequestContext, headers: ReturnType<typeof authHeaders>,
                           id: string, expected: string[]) {
  const response = await request.post('/api/v1/documents/'+id+'/export/html', {headers, timeout:60_000});
  const html = await response.text();
  expect(response.status(), response.ok() ? '' : html).toBe(200);
  // Parse inertly so script execution cannot mask stale or missing fields.
  const values = await page.evaluate(source => {
    const doc = new DOMParser().parseFromString(source, 'text/html');
    return Array.from(doc.querySelectorAll('p'), p => p.textContent || '')
      .flatMap(text => text.match(/(?<=\/)\d+\/\d+\/\d+/g) ?? []);
  }, html);
  expect(values).toEqual(expected);
  return html;
}

async function exportSectionDocx(page: Page, info: TestInfo, name: string) {
  const data = await exportDocx(page, info, name);
  await info.attach(name, {body:data, contentType});
  const record = 'browser-section-downloads.json';
  if (!info.attachments.some(a => a.name === record)) {
    const browser = page.context().browser()!;
    const metadata = {browser:browser.browserType().name(), browser_version:browser.version()};
    await info.attach(record, {body:Buffer.from(JSON.stringify(metadata)), contentType:'application/json'});
  }
  return data;
}

for (const name of ['switch','unequal']) test('Writer columns switch definitions in continuous sections '+name+' @ui', async ({page, request}, info) => {
  test.setTimeout(120_000);
  const auth = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Writer@12345');
  const headers = authHeaders(auth.token);
  await signIn(page, auth);
  const source = execFileSync(python, ['-B', join(__dirname, '../../tests/office/probe_sections.py'), '--fixture',name]);
  const unequal = name === 'unequal';
  const fields = ['1/1/2', ...Array(7).fill('7/1/2'), '7/2/2', '8/2/2'];
  const positions = async (root: Locator) => {
    const rows = root.locator('p');
    await expect(rows).toHaveCount(10);
    const points = await rows.evaluateAll(items => {
      const first = items[0].getBoundingClientRect();
      return items.slice(0, 9).map(item => {
        const rect = item.getBoundingClientRect();
        return {left: Math.round((rect.left-first.left)*.75), top: rect.top-first.top};
      });
    });
    expect(points.map(p => p.left)).toEqual(unequal ? [0,0,0,204,204,0,138,398,0] : [0,0,0,276,276,0,182,364,0]);
    // Firefox balances columns with fractional CSS pixel heights. Compare
    // directly against the first row so drift cannot accumulate unnoticed.
    const rowNumbers = [0,1,2,1,2,3,3,3,4];
    for (const [i, p] of points.entries()) {
      expect(Math.abs(p.top - 24*rowNumbers[i]), 'row '+i+' at '+p.top+'px').toBeLessThanOrEqual(1);
    }
    if (unequal) {
      const rules = root.locator('[data-writer-extra][data-writer-decoration]');
      await expect(rules).toHaveCount(3);
      expect(await rules.evaluateAll(nodes => nodes.map(rule => {
        const box = rule.getBoundingClientRect();
        const origin = rule.parentElement!.getBoundingClientRect();
        return Math.round((box.left+box.width/2-origin.left)*.75);
      }))).toEqual([192,132,383]);
      return;
    }
    await expect.poll(() => root.locator('section').evaluateAll(groups => groups.map(section => {
      const style = getComputedStyle(section);
      return [style.columnCount, Math.round(parseFloat(style.columnGap)*.75), style.columnRuleStyle];
    }))).toEqual([['2',24,'solid'],['3',18,'solid']]);
  };
  const editor = page.getByRole('textbox', {name:'Document body', exact:true});
  const open = async (bytes: Buffer) => {
    const id = await uploadDocx(request, headers, name+'.docx', bytes);
    await page.goto('/writer/'+id);
    await expect(editor.locator('[data-writer-field]')).toHaveText(fields.flatMap(s => s.split('/')), {timeout:30_000});
    await expect(page.locator('.writer-physical-page')).toHaveText(['HeadA/1/1/2','HeadD/8/2/2']);
    await positions(editor);
    return id;
  };
  await open(source);
  const id = await open(await exportSectionDocx(page, info, name+'-saved.docx'));
  const preview = await page.context().newPage();
  try {
    const html = await sectionHtml(page, request, headers, id, fields);
    await preview.setContent(html);
    for (const width of [1000, 650]) {
      await preview.setViewportSize({width, height:800});
      await positions(preview.locator('body'));
    }
  } finally {
    await preview.close();
  }
});

for (const name of ['different', 'variable', 'variable-soft', 'variable-long']) test('Writer columns distribute '+name+' across unequal tracks @ui', async ({page, request}, info) => {
  test.setTimeout(90_000);
  const auth = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Writer@12345');
  const headers = authHeaders(auth.token);
  await signIn(page, auth);
  const source = execFileSync(python, ['-B', join(__dirname, '../../tests/office/probe_sections.py'), '--fixture',name]);
  const single = name !== 'different';
  const long = name === 'variable-long';
  const soft = long || name === 'variable-soft';
  const fields = long ? ['2/2/2','7/1/2'] : single ? ['1/1/1','7/1/1'] : ['1/1/3','7/1/3','7/1/3','7/1/3','8/1/3'];
  const editor = page.getByRole('textbox', {name:'Document body', exact:true});
  const check = async (root: Locator) => {
    await expect.poll(() => root.locator('[data-writer-balance]').evaluateAll(grids => grids.map(grid => {
      const origin = grid.getBoundingClientRect();
      return Array.from(grid.querySelectorAll('p'), p => {
        const box = p.getBoundingClientRect();
        return [Math.round((box.left-origin.left)*.75), Math.round(box.width*.75)];
      });
    }))).toEqual(single ? [Array.from({length:long ? 2 : 1}, () => [[0,126],[138,230],[398,130]]).flat()] :
      [[[0,180]],[[0,126],[138,230],[398,130]],[[0,180]]]);
    if (single) {
      const parts = root.locator('[data-writer-balance] p');
      if (soft) {
        const font = await parts.first().evaluate(p => {
          const style = getComputedStyle(p);
          return [style.fontFamily.split(',')[0], Math.round(parseFloat(style.fontSize)*.75)];
        });
        expect(font).toEqual(['Arial', 11]);
      }
      await expect.poll(() => parts.evaluateAll(nodes => nodes.map(p =>
        p.textContent?.match(/Row\d+/g)?.map(s => Number(s.slice(3)))))).toEqual(
          long ? [[0,1,2,3,4],[5,6,7,8,9,10,11,12,13,14],[15,16,17,18,19],
                  [20,21,22],[23,24,25,26,27,28],[29,30,31]] :
          soft ? [[0,1,2],[3,4,5,6,7,8],[9,10,11]] : [[0,1,2],[3,4,5],[6,7,8]]);
    }
  };
  const open = async (bytes: Buffer) => {
    const id = await uploadDocx(request, headers, name+'.docx', bytes);
    await page.goto('/writer/'+id);
    await expect(editor.locator('[data-writer-field]')).toHaveText(fields.flatMap(s => s.split('/')), {timeout:30_000});
    await expect(page.locator('.writer-physical-page')).toHaveText(long ? ['HeadA/1/2/2','HeadA/2/2/2'] : single ? ['HeadA/1/1/1'] :
      ['HeadA/1/1/3','HeadB/7/1/3','HeadD/8/1/3']);
    await check(editor);
    return id;
  };
  const id = await open(source);
  const load = async (key = id) => (await (await request.get('/api/v1/documents/'+key, {headers})).json()).data;
  const before = await load();
  const trace = process.env.SYNTRA_DATABASE_TRACE;
  const url = '/api/v1/documents/'+id;
  const record = (type:string, data:object) => info.annotations.push({type, description:JSON.stringify(data)});
  if (trace) {
    record('edit', {start:Date.now(), version:before.version});
    page.on('response', response => {
      if (new URL(response.url()).pathname === url && response.request().method() !== 'GET') {
        record('save', {received:Date.now(), requestId:response.headers()['x-request-id'], status:response.status()});
      }
    });
  }
  const target = long ? 'Row31' : soft ? 'Row11' : single ? 'Row8' : 'Star';
  await editEnd(page, editor.locator('[data-writer-extra] [data-writer-run]').filter({hasText:target}).last(), '!');
  await expect.poll(async () => {
    if (!trace) return (await load()).version;
    const start = Date.now();
    const response = await request.get(url, {headers});
    const {version} = (await response.json()).data;
    record('version', {start, received:Date.now(), requestId:response.headers()['x-request-id'], version});
    return version;
  }).toBeGreaterThan(before.version);
  const after = await load();
  expect(after.content.body.map((b:{id:string}) => b.id)).toEqual(before.content.body.map((b:{id:string}) => b.id));
  expect(after.content.professional.sections).toEqual(before.content.professional.sections);
  const paragraphs = (doc: typeof before) => doc.content.body.map((p: {runs:{text:string}[]}) =>
    p.runs.map(r => r.text).join(''));
  const expected = paragraphs(before).map((s:string) => s.replace(target, target+'!'));
  expect(paragraphs(after)).toEqual(expected);
  const savedId = await open(await exportSectionDocx(page, info, name+'-saved.docx'));
  expect(paragraphs(await load(savedId))).toEqual(expected);
  await expect(editor).toContainText(target+'!');
  const preview = await page.context().newPage();
  try {
    await preview.setContent(await sectionHtml(page, request, headers, savedId, fields));
    for (const width of [730, 1050]) {
      await preview.setViewportSize({width, height:800});
      await check(preview.locator('body'));
      await expect(preview.locator('body')).toContainText(target+'!');
    }
  } finally {
    await preview.close();
  }
});

test('Writer columns share section tracks and restart after the last column @ui', async ({page, request}, info) => {
  test.setTimeout(120_000);
  const auth = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Writer@12345');
  const headers = authHeaders(auth.token);
  await signIn(page, auth);
  const tool = join(__dirname, '../../tests/office/probe_sections.py');
  const editor = page.getByRole('textbox', {name:'Document body', exact:true});
  const flowCases = {
    'flow-six': {
      rows:6, coords:[[0,0,0,0,0,182,364],[0,182]], bands:['HeadA/1/1/2','HeadC/8/1/2'],
      rest:['7/1','8/1','8/1']
    },
    'flow-eleven': {
      rows:11, coords:[[0,0,0,0,0,182,182,182,182,182,364],[0,182,364]], bands:['HeadA/1/1/2','HeadB/7/1/2'],
      rest:['7/1','7/1','7/1']
    },
    'flow-sixteen': {
      rows:16, coords:[[0,0,0,0,0,182,182,182,182,182,364,364,364,364,364],[0,182,364],[0]],
      bands:['HeadA/1/2/3','HeadA/2/2/3','HeadD/8/1/3'], rest:['7/1','7/1','8/1']
    }
  };
  for (const name of ['chain', 'equivalent', 'mixed', 'hard', ...Object.keys(flowCases)]) {
    const source = execFileSync(python, ['-B', tool, '--fixture', name]);
    const id = await uploadDocx(request, headers, name + '.docx', source);
    await page.goto('/writer/' + id);
    const chain = name === 'chain' || name === 'equivalent', mixed = name === 'mixed';
    const flow = flowCases[name as keyof typeof flowCases];
    const coords = flow?.coords ?? (chain ? [[0,182,364],[0]] : mixed ? [[0,182,364],[0,182]] : [[0,182],[0,182]]);
    const fields = flow ? [...Array.from({length:flow.rows}, (_,i) =>
      flow.rows === 16 ? (i < 15 ? '1/2' : '2/2') : '1/1'), ...flow.rest]
      : chain ? ['1/1','7/1','7/1','8/1'] : [...Array(mixed ? 2 : 1).fill('1/1'),'7/2','8/2','8/1'];
    const checkColumns = async (groups: Locator, positions = coords) => {
      await expect.poll(() => groups.evaluateAll(nodes => nodes.flatMap(group => {
        const box = group.getBoundingClientRect();
        const rows: number[][] = [];
        for (const paragraph of group.querySelectorAll('p')) {
          const rect = paragraph.getBoundingClientRect();
          const page = Math.floor(((rect.top-box.top)*.75 + 1) / 216);
          (rows[page] ??= []).push(Math.round((rect.left-box.left)*.75));
        }
        return rows;
      })), {timeout:15_000}).toEqual(positions);
    };
    const check = async () => {
      await expect(editor.locator('[data-writer-field]')).toHaveText(
        fields.flatMap(s => [...s.split('/'), flow?.rows === 16 ? '3' : '2']), {timeout:30_000});
      await expect(page.locator('.writer-physical-page')).toHaveText(
        flow?.bands ?? ['HeadA/1/1/2', chain ? 'HeadD/8/1/2' : 'HeadB/8/2/2']);
      await checkColumns(editor.locator('[data-writer-columns]'));
      await expect(editor.locator('[data-writer-decoration="column"]')).toHaveCount(chain || flow ? 3 : 2);
    };
    await check();
    const html = await sectionHtml(page, request, headers, id,
      fields.map(s => s + (flow?.rows === 16 ? '/3' : '/2')));
    const preview = await page.context().newPage();
    try {
      await preview.setViewportSize({width:736, height:1000});
      await preview.setContent(html);
      await checkColumns(preview.locator('.writer-section'));
    } finally {
      await preview.close();
    }
    if (chain) {
      // End A with a manual break. B starts in the third column, leaving
      // the second track empty. C and D move to the following sheet.
      const endpoint = '/api/v1/documents/' + id;
      const {content, version} = (await (await request.get(endpoint, {headers})).json()).data;
      const sections = content.professional.sections;
      content.body.splice(sections[0].start_block, 0, {type:'ColumnBreak'});
      for (const section of sections) section.start_block++;
      await page.goto('/files');
      expect((await request.put(endpoint, {headers, data:{expected_version:version, content}})).ok()).toBe(true);
      await page.goto('/writer/' + id);
      await expect(page.locator('.writer-physical-page')).toHaveText(['HeadA/1/1/2','HeadC/8/1/2']);
      await checkColumns(editor.locator('[data-writer-columns]'), [[0,364],[0,182]]);
      await expect(editor.locator('[data-writer-track]').nth(1)).toBeEmpty();
    }
    if (mixed || flow?.rows === 16) {
      const label = mixed ? 'Beta' : 'Row15';
      const version = async () => (await (await request.get('/api/v1/documents/'+id, {headers})).json()).data.version;
      const before = await version();
      await editEnd(page, editor.locator('[data-writer-run]').filter({hasText:label}).first(), '!');
      await expect.poll(version).toBeGreaterThan(before);
      await check();
      const saved = await exportSectionDocx(page, info, name+'-edit.docx');
      const reopened = await uploadDocx(request, headers, name+'-edit.docx', saved);
      await page.goto('/writer/' + reopened);
      await check();
      await expect(editor).toContainText(label+'!');
    }
  }
});

for (const [name, count, offset, bands] of [
  ['flow-lines', 8, 0, ['HeadA/1/1/2','HeadC/8/1/2']],
  ['flow-soft', 18, 0, ['HeadA/1/2/3','HeadA/2/2/3','HeadD/8/1/3']],
  ['flow-long', 18, 0, ['HeadA/1/2/3','HeadA/2/2/3','HeadD/8/1/3']],
  ['flow-deep', 33, 0, ['HeadA/1/3/4','HeadA/2/3/4','HeadA/3/3/4','HeadD/8/1/4']],
  ['flow-offset', 13, 1, ['HeadA/1/1/2','HeadB/8/2/2']],
  ['flow-wrap', 23, 0, ['HeadA/1/2/3','HeadA/2/2/3','HeadD/8/1/3']],
  ['flow-tracks', 33, 0, ['HeadA/1/3/4','HeadA/2/3/4','HeadA/3/3/4','HeadD/8/1/4']],
  ['flow-gaps', 13, 1, ['HeadA/1/1/2','HeadB/8/2/2']],
] as const) test('Writer columns place a paragraph across sheets '+name+' @ui', async ({page, request}, info) => {
  test.setTimeout(90_000);
  const auth = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Writer@12345');
  const headers = authHeaders(auth.token);
  await signIn(page, auth);
  const tool = join(__dirname, '../../tests/office/probe_sections.py');
  const source = execFileSync(python, ['-B', tool, '--fixture', name]);
  const id = await uploadDocx(request, headers, name+'.docx', source);
  await page.goto('/writer/' + id);
  const grid = page.locator('[data-writer-column-flow]');
  const softTracks = name === 'flow-wrap';
  const lines = softTracks ? 18 : count;
  const sheets = Math.ceil((offset*5+lines)/15);
  const starts = softTracks || name === 'flow-tracks' ? [0,138,398] : name === 'flow-gaps' ? [0,172,368] : [0,182,364];
  const parts = starts[1] === 182 ? sheets : Math.ceil(lines/5);
  const point = (label: string, column: number) => [label, starts[column%3], Math.floor(column/3)];
  const expected = [
    ...(offset ? [point('Alpha', 0)] : []),
    ...Array.from({length:count}, (_,i) => {
      if (!softTracks) return point('Row'+i, offset+Math.floor(i/5));
      const label = 'Row'+String(i).padStart(2,'0');
      if (i < 5) return point(label,0);
      if (i < 15) return [label, (i-5)%2 ? expect.closeTo(239, -1) : 138, 0];
      return point(label,i < 20 ? 2 : 3);
    }),
    ...['Beta','Gamma','Delta'].slice(offset).map((label, i) => point(label, offset+Math.ceil(lines/5)+i)),
  ];
  const check = async (group: Locator) => {
    await expect(group.locator('p')).toHaveCount(4+parts-1);
    await expect(group.locator('[data-writer-paragraph-part]')).toHaveCount(parts-1);
    await expect.poll(() => group.evaluate(grid => {
      const box = grid.getBoundingClientRect();
      const text = document.createTreeWalker(grid, NodeFilter.SHOW_TEXT);
      const points = [];
      for (let node; (node = text.nextNode());) {
        for (const match of (node.textContent || '').matchAll(/Row\d+|Alpha|Beta|Gamma|Delta/g)) {
          const range = document.createRange();
          range.setStart(node, match.index!);
          range.setEnd(node, match.index! + 1);
          const rect = range.getBoundingClientRect();
          points.push([match[0], Math.round((rect.left-box.left)*.75), Math.floor((rect.top-box.top)*.75/216)]);
        }
      }
      return points;
    })).toEqual(expected);
  };
  const checkEditor = async () => {
    // The empty editor can mount while the document is still loading.
    await expect(grid).toBeVisible({timeout:30_000});
    await expect(page.locator('.writer-physical-page')).toHaveText([...bands]);
    await check(grid);
    const fields = grid.locator('[data-writer-field]');
    await expect(fields).toHaveCount(12);
    await expect(fields.nth(offset*3)).toHaveText(String(offset ? 8 : sheets));
    await expect(fields.nth(offset*3+1)).toHaveText(String(sheets));
    await expect(fields.nth(offset*3+2)).toHaveText(String(bands.length));
  };
  await checkEditor();
  const counters = offset ? ['1/1/2', '8/2/2', '8/1/2', '8/1/2'] :
    [sheets+'/'+sheets, '7/1', sheets === 1 ? '8/1' : '7/1', '8/1'].map(s => s+'/'+bands.length);
  const html = await sectionHtml(page, request, headers, id, counters);
  const preview = await page.context().newPage();
  try {
    await preview.setViewportSize({width:736, height:1000});
    await preview.setContent(html);
    await check(preview.locator('[data-writer-column-flow]'));
    await preview.setViewportSize({width:720, height:950});
    await check(preview.locator('[data-writer-column-flow]'));
  } finally {
    await preview.close();
  }
  if (sheets === 1) return;
  const load = async (key = id) => (await (await request.get('/api/v1/documents/'+key,{headers})).json()).data;
  const before = await load();
  const label = 'Row'+(count-1);
  const run = grid.locator('[data-writer-paragraph-part] [data-writer-run]').filter({hasText:label}).last();
  await editEnd(page, run, '!');
  await expect.poll(async () => (await load()).version).toBeGreaterThan(before.version);
  const after = await load();
  expect(after.content.body.map((b: {id:string}) => b.id)).toEqual(before.content.body.map((b: {id:string}) => b.id));
  expect(after.content.professional.sections).toEqual(before.content.professional.sections);
  const text = (doc: typeof before) => doc.content.body[offset].runs.map((r: {text:string}) => r.text).join('');
  let expectedText = text(before).replace(label, label+'!');
  expect(text(after)).toBe(expectedText);
  await checkEditor();
  if (name === 'flow-soft') {
    // Select across the visual page boundary inside one unbroken text run.
    await grid.evaluate(group => {
      group.closest<HTMLElement>('[contenteditable=true]')!.focus();
      const text = document.createTreeWalker(group, NodeFilter.SHOW_TEXT);
      const range = document.createRange();
      for (let node; (node = text.nextNode());) {
        const value = node.textContent!;
        if (value.includes('Row14')) range.setStart(node, value.indexOf('Row14') + 'Row14mmmmmmmmmmm'.length);
        if (value.includes('Row15')) range.setEnd(node, value.indexOf('Row15') + 5);
      }
      const selection = document.getSelection()!;
      selection.removeAllRanges();
      selection.addRange(range);
    });
    await page.keyboard.insertText('n Row15');
    expectedText = expectedText.replace('m Row15', 'n Row15');
    await expect.poll(async () => text(await load())).toBe(expectedText);
    expect((await load()).content.professional.sections).toEqual(before.content.professional.sections);
    await checkEditor();
  }
  const saved = await exportSectionDocx(page, info, name+'-edited.docx');
  const reopened = await uploadDocx(request, headers, name+'-edited.docx', saved);
  await page.goto('/writer/' + reopened);
  await checkEditor();
  await expect(grid).toContainText(label+'!');
  const imported = await load(reopened);
  expect(imported.content.body).toHaveLength(before.content.body.length);
  expect(text(imported)).toBe(expectedText);
});

const columnTables = ['long-grid', 'merged-head', 'nested', 'deep-head', 'parallel',
  'kept-nested', 'kept-head', 'kept-parallel', 'kept-text', 'kept-flow',
  'span-left', 'span-right', 'span-label', 'span-short', 'fixed-left', 'fixed-right', 'fixed-label',
  'minimum-left', 'minimum-right', 'minimum-label'];
for (const sample of columnTables) test('Writer columns preserve table rows '+sample+' across unequal tracks and edits @ui', async ({page,request},info) => {
  test.setTimeout(120_000);
  const auth = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Writer@12345');
  const headers = authHeaders(auth.token);
  await signIn(page,auth);
  const tool = join(__dirname,'../../tests/office/probe_forced_layout.py');
  const source = execFileSync(python,['-B',tool,'--fixture',sample]);
  const grid = page.locator('[data-writer-balance]');
  const fixed = sample.startsWith('fixed-');
  const left = sample.endsWith('-left') || sample==='span-short';
  const right = sample.endsWith('-right') || sample.endsWith('-label');
  const kept = sample.startsWith('kept-');
  const flow = sample==='kept-flow';
  const lastWord = flow ? 'X00143' : 'X00093';
  const deep = sample==='deep-head' || sample==='kept-head';
  const depth = deep ? 2 : left || sample.endsWith('nested') || sample.endsWith('parallel') ? 1 : 0;
  const shortTable = sample.endsWith('parallel') || sample.endsWith('-right');
  const sideRows = shortTable ? 66 : sample==='span-short' ? 2 : left ? 95 : right ? 1 : 0;
  const repeated = sample==='merged-head' || deep;
  const widths = deep ? [108,66,108] : flow ? [66,108,66,108] : [66,108,66];
  const check = async (group: Locator, edited: boolean) => {
    // Screen notes use popovers and HTML notes follow the body. Neither
    // allocates a printed footer, so 44 complete lines fit each full track.
    const lines = 44;
    const spans = sample==='span-short' ? [1,1,1] : [lines,lines,(left ? 95 : 94)-2*lines];
    const words = flow ? 144 : 94;
    const labels = Array.from({length:words}, (_,i) => 'X'+String(i).padStart(5,'0')+(edited && i===words-1 ? '!' : ''));
    const copies = group.locator('[data-writer-repeated]');
    await expect(copies).toHaveCount(repeated ? 2 : 0);
    const rows = group.locator(':is(td,[data-writer-fixed]) > p:not([data-writer-repeated] p)');
    if (flow) {
      await expect.poll(() => rows.evaluateAll(nodes => nodes.map(p => p.textContent?.match(/X\d{5}!?/g))))
        // The last page has twelve table words and six more body words.
        // Balance them into six lines at each of the two real widths.
        .toEqual([labels.slice(0,lines),labels.slice(lines,3*lines),labels.slice(3*lines,138),labels.slice(138)]);
      await expect(group.locator('td > [data-writer-paragraph-part]')).toHaveCount(3);
    } else {
      await expect(rows.filter({hasText:/^X000(?:[0-8]\d|9[0-3])/})).toHaveText(labels);
    }
    if (kept) {
      const second = lines - (repeated ? 2 : 0);
      const counts = flow ? widths.map(() => 1) : [lines, second, words+depth-lines-second];
      await expect.poll(() => group.locator('[data-writer-column] > table').evaluateAll(tables =>
        tables.map(node => {
          const row = (node as HTMLTableElement).rows[0];
          const labels = Array.from(row.querySelectorAll('p')).filter(p =>
            !p.closest('[data-writer-repeated]') && p.textContent?.startsWith('X'));
          return [row.style.breakInside, labels.length];
        }))).toEqual(counts.map(n => ['avoid', n]));
    }
    if (depth) {
      await expect(group.locator(':is(td,[data-writer-fixed]) > p').filter({hasText:/^X0009[45]$/}))
        .toHaveText(['X00094','X00095'].slice(0,depth));
    }
    if (sideRows) {
      const other = group.locator(':is(td,[data-writer-fixed]) > p').filter({hasText:/^Y/});
      await expect(other).toHaveText(Array.from({length:sideRows}, (_,i) => 'Y'+String(i).padStart(2,'0')));
    }
    if (fixed) {
      await expect.poll(() => group.locator('[data-writer-column] > table').evaluateAll(tables =>
        tables.map(t => {
          const frames = Array.from(t.querySelectorAll<HTMLElement>('[data-writer-fixed]'));
          const visible = frames.every(frame => {
            const box = frame.getBoundingClientRect();
            const span = (frame.parentElement as HTMLTableCellElement).rowSpan;
            return getComputedStyle(frame).overflow==='clip' && Math.abs(box.height*.75-16*span)<1 &&
              Array.from(frame.children).every(node => {
                const child = node.getBoundingClientRect();
                return child.top>=box.top-1 && child.bottom<=box.bottom+1;
              });
          });
          return [frames.length,visible];
        }))).toEqual(spans.map(n => [n+1,true]));
    }
    if (left || right) {
      await expect.poll(() => group.locator('[data-writer-column] > table').evaluateAll((tables, col) =>
        tables.map(node => {
          const rows = (node as HTMLTableElement).rows;
          return [rows.length,rows[0].cells.length,rows[0].cells[col].rowSpan,
            Array.from(rows).slice(1).every(row => row.cells.length===1)];
        }), left ? 0 : 1)).toEqual(spans.map(span => [span,2,span,true]));
    }
    if (repeated) {
      const source = group.locator('[data-writer-note]').first();
      if (await source.count()) {
        await expect(source).toHaveAttribute('data-writer-label','5');
        await expect(copies.locator('tr')).toHaveText(['X00000','X000015','X00000','X000015']);
      } else {
        await expect(copies.locator('tr')).toHaveText(['X00000','X00001','X00000','X00001']);
        const links = group.locator('sup a');
        const href = await links.first().getAttribute('href');
        expect(href).toMatch(/^#writer-footnote-/);
        await expect(copies.locator('sup a')).toHaveCount(2);
        expect(await copies.locator('sup a').evaluateAll(nodes => nodes.map(a =>
          [a.getAttribute('href'),getComputedStyle(a,'::before').content]))).toEqual([[href,'"5"'],[href,'"5"']]);
      }
      if (sample==='merged-head') await expect(copies.locator('td[rowspan="2"]')).toHaveCount(2);
      await expect(copies.locator('[id],[data-writer-note],[data-writer-block-id]')).toHaveCount(0);
    }
    await expect.poll(() => group.locator('[data-writer-column] > table').evaluateAll(tables => tables.map(t => {
      const track = t.closest<HTMLElement>('[data-writer-column]')!;
      const box = track.getBoundingClientRect();
      const rows = Array.from((t as HTMLTableElement).rows, r => r.getBoundingClientRect());
      const children = Array.from(t.querySelectorAll('table'), child => {
        const r = child.getBoundingClientRect(), cell = child.closest('td')!.getBoundingClientRect();
        return Math.abs(r.left-cell.left)<1 && Math.abs(r.right-cell.right)<1;
      });
      return [Number(track.style.gridRowStart), Math.round(box.width*.75),
        rows.every(r => Math.abs(r.left-box.left)<1 && Math.abs(r.right-box.right)<1), ...children];
    }))).toEqual(widths.map((width,i) => [i>=2 ? 2 : 1, width, true,
      ...Array(depth+(shortTable && i<2 ? 1 : 0)).fill(true)]));
  };
  const id = await uploadDocx(request,headers,sample+'.docx',source);
  await page.goto('/writer/'+id);
  await expect(page.locator('.connection-status')).toHaveText('Connected',{timeout:30_000});
  await check(grid,false);
  if (repeated) {
    await expect(grid.locator('[data-writer-repeated][inert]')).toHaveCount(2);
    await expect(grid.locator('[data-writer-note]')).toHaveCount(3);
    if (sample==='merged-head') await expect(grid.locator('td[rowspan="3"]')).toHaveCount(1);
  }
  const url = '/api/v1/documents/'+id;
  const html = await request.post(url+'/export/html',{headers});
  expect(html.status()).toBe(200);
  const preview = await page.context().newPage();
  try {
    await preview.setContent(await html.text());
    await expect(preview.locator('ol.writer-notes li')).toHaveCount(3);
    const exported = preview.locator('[data-writer-balance]');
    await check(exported,false);
    if (flow) {
      // Exercise the exported resize handler. Expanding the track must
      // restore one paragraph, including whitespace and all three links.
      const counts = await exported.evaluate((node: HTMLElement) => {
        const parts = () => Array.from(node.querySelectorAll('td > p'), p => p.textContent ?? '');
        const text = parts().join('');
        const original = node.style.getPropertyValue('--writer-page-height');
        const results = [250,438,5000,375,5000].map(height => {
          node.style.setProperty('--writer-page-height',
            'calc('+height+'pt + var(--writer-margin-top) + var(--writer-margin-bottom))');
          window.dispatchEvent(new Event('resize'));
          const blocks = parts();
          if (blocks.join('') !== text || node.querySelectorAll('sup a').length !== 3)
            throw new Error('Cell content or references changed during reflow');
          return blocks.length;
        });
        node.style.setProperty('--writer-page-height', original);
        window.dispatchEvent(new Event('resize'));
        return results;
      });
      expect(counts).toEqual([8,4,1,6,1]);
      await check(exported,false);
    }
  } finally {
    await preview.close();
  }
  const load = async () => (await (await request.get(url,{headers})).json()).data;
  const before = await load();
  await editEnd(page,grid.locator('[data-writer-table-part] [data-writer-run]').filter({hasText:lastWord}),'!');
  await expect.poll(async () => (await load()).version).toBeGreaterThan(before.version);
  const after = await load();
  expect(after.content.body.map((b:{id:string})=>b.id)).toEqual(before.content.body.map((b:{id:string})=>b.id));
  let table = after.content.body[0];
  if (fixed || sample.startsWith('minimum-')) {
    for (const row of table.rows) {
      expect(row.height.twips).toBe(320);
      expect(!!row.height.exact).toBe(fixed);
    }
  }
  for (let level=0;level<depth;level++) {
    expect(table.rows).toHaveLength(left ? sideRows : 1);
    if (kept) expect(table.rows[0].keep_together).toBe(true);
    if (left) expect(table.rows[0].cells[0].row_span).toBe(sideRows);
    const blocks = table.rows[0].cells[0].blocks;
    expect(blocks).toHaveLength(2);
    expect(blocks[1].runs[0].text).toBe('X0009'+(3+depth-level));
    table = blocks[0];
  }
  if (flow || sample==='kept-text') {
    expect(table.rows).toHaveLength(1);
    expect(table.rows[0].keep_together).toBe(true);
    expect(table.rows[0].cells[0].blocks).toHaveLength(flow ? 1 : 94);
  } else expect(table.rows).toHaveLength(94);
  if (right) expect(table.rows[0].cells[1].row_span).toBe(94);
  await check(grid,true);
  await expect.poll(() => grid.evaluate(() => {
    const caret = document.getSelection();
    return caret?.anchorNode?.parentElement?.closest('p')?.textContent;
  })).toMatch(new RegExp(lastWord+'!$'));
  const saved = await exportSectionDocx(page,info,sample+'-edited.docx');
  const reopened = await uploadDocx(request,headers,sample+'-edited.docx',saved);
  await page.goto('/writer/'+reopened);
  await check(grid,true);
});

test('Writer columns balance the remaining tracks after each forced break @ui', async ({page, request}) => {
  test.setTimeout(120_000);
  const auth = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Writer@12345');
  const headers = authHeaders(auth.token);
  await signIn(page, auth);
  const tool = join(__dirname, '../../tests/office/probe_columns.py');
  const check = async (groups: Locator, overflow: boolean) => {
    await expect(groups).toHaveCount(3, {timeout:30_000});
    await expect.poll(() => groups.evaluateAll(items => items.map(group => {
      const box = group.getBoundingClientRect();
      const text = document.createTreeWalker(group, NodeFilter.SHOW_TEXT);
      const fields = [];
      for (let node; (node = text.nextNode());) {
        for (const match of (node.textContent || '').matchAll(/Lead\d|Cell\d\d|Spill\d/g)) {
          const range = document.createRange();
          range.setStart(node, match.index!);
          range.setEnd(node, match.index!+1);
          const rect = range.getBoundingClientRect();
          fields.push([match[0], Math.round((rect.left-box.left)*.75), Math.floor((rect.top-box.top)*.75/132)]);
        }
      }
      const tracks = Array.from(group.querySelectorAll(':scope > [data-writer-column]'),
        item => Math.round(item.getBoundingClientRect().width*.75));
      return [group.querySelectorAll('.writer-column-break').length, tracks, fields];
    }))).toEqual([1,2,3].map(n => {
      const extra = overflow && n === 1;
      return [extra ? 3 : n === 2 ? 2 : 1, extra ? [120,180,180,120,180,180] : [120,180,180],
        [['Lead'+n,0,0], ...Array.from({length:6}, (_, i) => ['Cell'+n+i, i < 3 ? 138 : 348, 0]),
          ...Array.from({length:extra ? 9 : 0}, (_, i) => ['Spill'+i,[0,138,348][Math.floor(i/3)],1])]];
    }));
  };
  for (const name of ['mixed-columns', 'mixed-short', 'mixed-overflow']) {
    const overflow = name === 'mixed-overflow';
    const source = execFileSync(python, ['-B', tool, '--fixture', name]);
    const id = await uploadDocx(request, headers, name + '.docx', source);
    await page.goto('/writer/' + id);
    await check(page.locator('[data-writer-columns]'), overflow);
    await expect(page.locator('.writer-physical-page')).toHaveCount(overflow ? 4 : 3);
    const html = await request.post('/api/v1/documents/'+id+'/export/html', {headers});
    expect(html.status()).toBe(200);
    const preview = await page.context().newPage();
    try {
      // 528pt body plus the standalone stylesheet's one-em padding on each side.
      await preview.setViewportSize({width:736, height:1000});
      await preview.setContent(await html.text());
      await check(preview.locator('.writer-section'), overflow);
    } finally {
      await preview.close();
    }
  }
});

test('Writer anchors follow the actual column after reflow and reimport @ui', async ({page, request}, info) => {
  test.setTimeout(100_000);
  const auth = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Writer@12345');
  const headers = authHeaders(auth.token);
  await signIn(page, auth);
  const editor = page.getByRole('textbox', { name:'Document body', exact:true });
  const tool = join(__dirname, '../../tests/office/probe_column_anchors.py');
  const preview = await page.context().newPage();
  const check = async (root:Locator, col:number, width:number, sheet:number) => {
    const y = (sheet-1)*216;
    await expect.poll(() => root.locator('[data-writer-balance]').evaluateAll(grids => grids.map(grid => {
      const origin = grid.getBoundingClientRect();
      const box = (element:Element) => {
        const b = element.getBoundingClientRect();
        return [b.left-origin.left, b.top-origin.top, b.width, b.height].map(v => Math.round(v*.75));
      };
      const mark = Array.from(grid.querySelectorAll('p')).find(p => p.textContent?.includes('Mark'));
      return [mark && box(mark).slice(0,3), ...Array.from(grid.querySelectorAll('img'), img => box(img.parentElement!))];
    }))).toEqual([[[col,y,width],[col+width-30,y,30,24],[498,y+32,30,24],[col+width/2-15,y-42,30,24]]]);
  };
  const open = async (name:string, input:Buffer, col:number, width:number, sheet:number) => {
    const id = await uploadDocx(request,headers,name+'.docx',input);
    await page.goto('/writer/'+id);
    await expect(page.locator('.writer-physical-page')).toHaveCount(sheet,{timeout:20_000});
    await check(editor,col,width,sheet);
    await preview.setContent(await sectionHtml(page,request,headers,id,[]));
    for (const viewport of [740,1050]) {
      await preview.setViewportSize({width:viewport,height:720});
      await check(preview.locator('body'),col,width,sheet);
      await expect.poll(() => preview.locator('[data-writer-columns] img').evaluateAll(images => images.map(img => {
        const box = img.parentElement!.getBoundingClientRect();
        const hit = document.elementFromPoint(box.left+box.width/2,box.top+box.height/2);
        return hit?.closest('a')?.getAttribute('href');
      }))).toEqual(Array(3).fill('https://example.org/Floating?a=1&b=2'));
    }
    return id;
  };
  try {
    for (const [name,col,width,sheet] of [['anchor-last',398,130,1],['anchor-next',0,126,2],
      ['anchor-return',138,230,2],['anchor-middle',138,230,1]] as const) {
      const input = execFileSync(python,['-B',tool,'--fixture',name]);
      const id = await open(name,input,col,width,sheet);
      if (name !== 'anchor-middle') continue;
      const version = async () => (await (await request.get('/api/v1/documents/'+id,{headers})).json()).data.version;
      const before = await version();
      await editEnd(page,editor.locator('[data-writer-run]').filter({hasText:'Row0'}).first(),
        Array.from({length:10}, (_,i) => '\nRow'+(i+1)).join(''));
      await check(editor,0,126,2);
      await expect.poll(version).toBeGreaterThan(before);
      const saved = await exportSectionDocx(page,info,'anchor-moved.docx');
      await open('anchor-moved',saved,0,126,2);
    }
  } finally {
    await preview.close();
  }
});

test('Writer anchors wrap both sides of pictures after editing @ui', async ({page, request}, info) => {
  test.setTimeout(120_000);
  const auth = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Writer@12345');
  const headers = authHeaders(auth.token);
  await signIn(page, auth);
  const editor = page.getByRole('textbox', {name:'Document body', exact:true});
  const tool = join(__dirname, '../../tests/office/probe_wrap.py');
  const preview = await page.context().newPage();
  const check = async (root:Locator, name:string, edited=false) => {
    const through = name === 'through';
    const pair = name === 'pair';
    const expected = pair ? [0,30,114,144,234] : [0,30,210,240];
    const second = through ? [0,30,90,120,150,210,240] : expected;
    const text = Array.from({length:72}, (_,i) => 'X'+String(i).padStart(3,'0'));
    if (edited) text.unshift('X999');
    await expect.poll(() => root.evaluate(node => {
      const p = node.querySelector('p')!;
      if (!p) return null;
      const rect = p.getBoundingClientRect();
      const walker = document.createTreeWalker(p, NodeFilter.SHOW_TEXT);
      const rows:number[][] = [[],[]];
      let top:number | undefined;
      for (let part; (part=walker.nextNode());) {
        for (const word of (part.textContent || '').matchAll(/X\d{3}/g)) {
          const range = document.createRange();
          range.setStart(part,word.index!);
          range.setEnd(part,word.index!+4);
          const box = range.getBoundingClientRect();
          top ??= box.top;
          const row = Math.round((box.top-top)/24);
          rows[row]?.push(Math.round((box.left-rect.left)*.75));
        }
      }
      const pictures = [...p.querySelectorAll('img')].map(img =>
        Math.round((img.parentElement!.getBoundingClientRect().left-rect.left)*.75));
      return {rows, pictures, text:p.textContent};
    }), {timeout:10_000}).toEqual({rows:[expected,second],pictures:pair?[60,180]:[60],text:text.join(' ')});
  };
  const open = async (name:string, data:Buffer, edited=false) => {
    const id = await uploadDocx(request,headers,'wrap-'+(edited?'edited':name)+'.docx',data);
    await page.goto('/writer/'+id);
    await expect(editor).toBeVisible({timeout:30_000});
    await check(editor,name,edited);
    await preview.setViewportSize({width:390,height:720});
    await preview.setContent(await sectionHtml(page,request,headers,id,[]));
    await check(preview.locator('body'),name,edited);
    await preview.setViewportSize({width:900,height:720});
    await preview.setViewportSize({width:390,height:720});
    await check(preview.locator('body'),name,edited);
    return id;
  };
  try {
    for (const name of ['tight','pair','through']) {
      const id = await open(name,execFileSync(python,['-B',tool,'--fixture',name]));
      if (name !== 'through') continue;
      const version = async () => (await (await request.get('/api/v1/documents/'+id,{headers})).json()).data.version;
      const before = await version();
      await editor.locator('p').first().evaluate(p => {
        (p.closest('[contenteditable=true]') as HTMLElement).focus();
        const walker = document.createTreeWalker(p,NodeFilter.SHOW_TEXT);
        for (let part; (part=walker.nextNode());) {
          if (part.textContent?.startsWith('X000')) {
            document.getSelection()!.collapse(part,0);
            return;
          }
        }
        throw new Error('Missing word at first anchor');
      });
      await page.keyboard.insertText('X999 ');
      await check(editor,name,true);
      await expect.poll(version).toBeGreaterThan(before);
      await open(name,await exportSectionDocx(page,info,'wrap-edited.docx'),true);
    }
  } finally {
    await preview.close();
  }
});

test('Writer anchors switch wrap sides on physical sheets after a page restart @ui', async ({page, request}) => {
  test.setTimeout(120_000);
  const auth = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Writer@12345');
  const headers = authHeaders(auth.token);
  await signIn(page, auth);
  const tool = join(__dirname, '../../tests/office/probe_binding_wrap.py');
  const editor = page.getByRole('textbox', { name: 'Document body', exact: true });
  for (const name of ['binding','restart','natural']) {
    const source = execFileSync(python, ['-B',tool,'--fixture',name]);
    const id = await uploadDocx(request, headers, name + '.docx', source);
    await page.goto('/writer/' + id);
    const sheets = page.locator('.writer-physical-page');
    const restart = name === 'restart';
    await expect(sheets).toHaveCount(restart ? 9 : 8, {timeout:30_000});
    if (restart) await expect(sheets.nth(1)).toHaveAttribute('data-parity-blank','');
    const sides = restart ? 'LLLRRLLR' : 'LRRLLRRL';
    const check = async (frames: Locator) => {
      await expect(frames).toHaveCount(8);
      await expect.poll(() => frames.evaluateAll(items => items.map((item, i) => {
        const box = item.getBoundingClientRect();
        const text = document.createTreeWalker(item.parentElement!, NodeFilter.SHOW_TEXT);
        for (let node; (node = text.nextNode());) {
          if (!node.textContent?.includes('Row0')) continue;
          const range = document.createRange();
          const start = node.textContent.indexOf('Row0');
          range.setStart(node,start);
          range.setEnd(node,start+4);
          const row = range.getBoundingClientRect();
          const right = getComputedStyle(item).cssFloat === 'right';
          const gap = right ? box.left-row.right : row.left-box.right;
          // Firefox rasterizes polygon exclusions to one CSS pixel.
          const expected = right ? 10 : 6;
          const tolerance = i < 4 ? .1 : .75;
          const actual = gap * .75;
          return [right ? 'R' : 'L', row.top < box.bottom && row.bottom > box.top,
            Math.abs(actual - expected) <= tolerance ? 'aligned' : actual];
        }
        return null;
      }))).toEqual(Array.from(sides, s => [s, true, 'aligned']));
    };
    await check(editor.locator('[data-binding-wrap]'));
    if (name === 'natural') continue;
    const html = await request.post('/api/v1/documents/'+id+'/export/html', {headers});
    expect(html.status()).toBe(200);
    const preview = await page.context().newPage();
    try {
      await preview.setContent(await html.text());
      await check(preview.locator('a:has(> img)'));
    } finally {
      await preview.close();
    }
  }
});

test('Writer mixed script fonts keep inherited slots and direction through one edit @ui',
  async ({page, request, browser, browserName}, info) => {
    test.setTimeout(120_000);
    const {headers, editor, url} = await openWriterSample(page, request, 'fonts');
    const runs = editor.locator('.writer-surface-run');
    const expected = [
      ['Latin','Arial',12,false,false,false], ['Ω','Times New Roman',12,false,false,false],
      ['é','Arial',12,false,false,false], ['中文','SimSun',12,false,false,false],
      ['āǎɑ','SimSun',12,false,false,false],
      ['Base','Courier New',14,false,true,true], ['É','Arial',14,false,true,true],
      ['שלום','Arial',16,true,false,true], ['CS42','Courier New',18,false,true,false],
      ['Direct','Times New Roman',14,true,false,false],
    ];
    const read = () => runs.evaluateAll(elements => elements.map(element => {
      const style = getComputedStyle(element);
      return [element.textContent, style.fontFamily.split(',')[0].replace(/["']/g, ''),
        Math.round(parseFloat(style.fontSize) * 7.5) / 10, style.fontWeight === '700',
        style.fontStyle === 'italic', style.direction === 'rtl'];
    }));
    await expect.poll(read).toEqual(expected);
    const layout: Record<string, unknown> = {};
    async function checkLayout(stage:string, flipped=false) {
      const values = await editor.locator('p').evaluateAll(ps => [1,2,4].map(i => {
        const p = ps[i];
        const css = getComputedStyle(p);
        const range = document.createRange();
        range.selectNodeContents(p);
        const text = range.getBoundingClientRect(), box = p.getBoundingClientRect();
        const scale = box.width / parseFloat(css.width);
        const inset = (css.textAlign === 'right' ? box.right - text.right : text.left - box.left) / scale;
        return [css.direction,css.textAlign,parseFloat(css.marginLeft),parseFloat(css.marginRight),
          parseFloat(css.textIndent),Math.round(inset),p.querySelector('[dir=rtl]') !== null];
      }));
      expect(values).toEqual([
        flipped ? ['ltr','left',48,16,24,24,false] : ['rtl','right',16,48,24,24,false],
        ['rtl','left',16,48,0,0,true],
        ['ltr','left',48,16,24,24,false],
      ]);
      layout[stage] = values;
    }
    const before = await read();
    await checkLayout('before');
    const stored = async () => (await (await request.get(url, {headers})).json()).data.content.body;
    const firstParagraph = async () => (await stored())[0].runs.map((r:{text:string}) => r.text);
    await editEnd(page, runs.nth(2), 'Backspace');
    await expect.poll(firstParagraph).toEqual(['Latin','Ω','中文','āǎɑ']);
    const deleted = await firstParagraph();
    await page.getByRole('button', {name:'Undo', exact:true}).click();
    await expect.poll(read).toEqual(expected);
    const undone = await read();
    await checkLayout('undone');
    await editEnd(page, runs.last(), 'Z');
    expected[9][0] = 'DirectZ';
    await expect.poll(async () => (await stored()).at(-1).runs.at(-1).text).toBe('DirectZ');
    await page.reload();
    await expect.poll(read).toEqual(expected);
    const saved = await read();
    await checkLayout('saved');
    async function reopen(stage: 'edited' | 'switch' | 'resaved', bytes?: Buffer) {
      const name = `fonts-${stage}.docx`;
      const body = bytes ?? await exportDocx(page, info, name);
      await info.attach(name, {body, contentType});
      const id = await uploadDocx(request, headers, name, body);
      await page.goto('/writer/' + id);
      await expect.poll(read).toEqual(expected);
      await checkLayout(stage,stage !== 'edited');
      if (stage !== 'switch') {
        const pdf = await request.post('/api/v1/documents/' + id + '/export/pdf', {headers, timeout:60_000});
        expect(pdf.status()).toBe(200);
        await info.attach(`fonts-${stage}.pdf`, {body:await pdf.body(), contentType:'application/pdf'});
      }
      return body;
    }

    const buffer = await reopen('edited');
    const reopened = await read();
    const switched = execFileSync(python, ['-B', '-c',
      'import sys, writer_fonts; sys.stdout.buffer.write(writer_fonts.restyle(sys.stdin.buffer.read()))'],
      {cwd: join(__dirname, '../../crates/export/tests'), input:buffer});
    for (const i of [0,2]) expected[i][1] = 'Times New Roman';
    expected[1][1] = 'Courier New';
    expected[4][1] = expected[5][1] = 'Arial';
    for (const i of [5,6,9]) expected[i][2] = 15;
    for (const i of [5,6]) expected[i][4] = expected[i][5] = false;
    await reopen('switch', switched);
    const restyled = await read();
    await reopen('resaved');
    await info.attach('browser-fonts.json', {contentType:'application/json',
      body:JSON.stringify({browser:browserName, browser_version:browser.version(), before, deleted, undone, saved, reopened,
        restyled, resaved:await read(), layout})});
  });

test('Writer tracked page breaks keep revisions and section numbers through review and reimport @ui',
  async ({page, request, browser, browserName}, info) => {
    test.setTimeout(180_000);
    const {headers, editor, url} = await openWriterSample(page, request, 'folio-breaks');
    const initial = page.url();
    const stages: Record<string, unknown> = {};
    function readPages() {
      return editor.evaluate(root => {
        const pages = Array.from(document.querySelectorAll('.writer-physical-page'), sheet => ({
          top: sheet.getBoundingClientRect().top,
          header: sheet.querySelector('.writer-page-header')?.textContent, body: '',
        }));
        const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
        for (let node = walker.nextNode(); node; node = walker.nextNode()) {
          const range = document.createRange();
          range.selectNodeContents(node);
          const y = range.getBoundingClientRect().top;
          const current = pages.findLast(p => p.top <= y);
          if (!current) return [];
          current.body += node.textContent;
        }
        return pages.map(({header, body}) => [header, body]);
      });
    }
    let api = url;
    const server = async () => (await (await request.get(api, { headers })).json()).data.content;
    const pending = async (count: number) => {
      await expect.poll(async () => (await server()).professional.revisions?.length ?? 0).toBe(count);
    };
    const roundTrip = async (stage: string, count: number, bodies: string[]) => {
      await pending(count);
      const expected = bodies.map((body,i) => ['Title' + (i+1), body]);
      expected.push(['Title11','Closing']);
      await expect.poll(readPages).toEqual(expected);
      const name = 'breaks-' + stage + '.docx';
      const buffer = await exportDocx(page, info, name);
      await info.attach(name, { body: buffer, contentType });
      const id = await uploadDocx(request, headers, name, buffer);
      api = '/api/v1/documents/' + id;
      await page.goto('/writer/' + id);
      await pending(count);
      await expect.poll(readPages).toEqual(expected);
      stages[stage] = await readPages();
      const pdf = await request.post(api + '/export/pdf', { headers, timeout: 60_000 });
      expect(pdf.status()).toBe(200);
      await info.attach('breaks-' + stage + '.pdf', { body: await pdf.body(), contentType: 'application/pdf' });
    };
    const button = (name: string) => page.getByRole('button', { name, exact: true });
    await roundTrip('pending', 2, ['North','MidSouth']);
    await button('Changes').click();
    const revisions = page.locator('.writer-revision');
    await expect(revisions).toHaveCount(2);
    await expect(revisions.nth(1)).toContainText('Ben · Delete · [page break]');
    await revisions.filter({ hasText:'Ada · Insert · [page break]' })
      .getByRole('button', {name:'Reject', exact:true}).click();
    await roundTrip('partial', 1, ['NorthMidSouth']);
    await button('Changes').click();
    await button('Reject all tracked changes').click();
    await roundTrip('rejected', 0, ['NorthMid','South']);
    api = url;
    await page.goto(initial);
    await button('Changes').click();
    await button('Accept all tracked changes').click();
    await roundTrip('accepted', 0, ['North','MidSouth']);
    await info.attach('browser-breaks.json', { contentType:'application/json',
      body: JSON.stringify({ browser: browserName, browser_version: browser.version(), stages }) });
  });

test('Writer preserves Strict logical indents through editing and reimport @ui', async ({page, request, browserName, browser}, info) => {
  test.setTimeout(120_000);
  const auth = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Writer@12345');
  await signIn(page, auth);
  const headers = authHeaders(auth.token);
  const name = 'strict-logical.docx';
  let id = await uploadDocx(request, headers, name, await readFile(join(__dirname, '../../crates/export/tests/fixtures', name)));
  const editor = page.getByRole('textbox', {name:'Document body', exact:true});
  const stages: Record<string,unknown> = {};
  async function measure(rows: Locator, edited: boolean) {
    await expect(rows).toHaveCount(8);
    const result = await rows.evaluateAll(async nodes => {
      await document.fonts.ready;
      return nodes.map(p => {
        const style = getComputedStyle(p);
        const range = document.createRange();
        range.selectNodeContents(p);
        const ink = range.getBoundingClientRect();
        const box = p.getBoundingClientRect();
        return {text:range.toString(), dir:style.direction, align:style.textAlign,
          left:box.left, right:box.right, first:ink.left, last:ink.right, em:parseFloat(style.fontSize)};
      });
    });
    expect(result.map(r => r.text)).toEqual(['BaseL','BaseR','LeadL',edited ? 'LeadREdit' : 'LeadR','TailR','TailL','Zero','First']);
    const left = result[0].left, right = result[1].right;
    for (const [i, r] of result.entries()) {
      const rtl = [1,3,4,6,7].includes(i);
      const leading = [0,0,2.5*r.em,2.5*r.em,24,24,0,3*r.em][i];
      const trailing = [0,0,16,16,1.25*r.em,1.25*r.em,-0.5*r.em,r.em][i];
      const alignRight = rtl !== (i === 4 || i === 5);
      expect(r.dir).toBe(rtl ? 'rtl' : 'ltr');
      expect(r.align).toBe(alignRight ? 'right' : 'left');
      expect(Math.abs(r.left-left-(rtl ? trailing : leading)),r.text).toBeLessThan(.3);
      expect(Math.abs(right-r.right-(rtl ? leading : trailing)),r.text).toBeLessThan(.3);
      const ink = alignRight ? r.right-r.last : r.first-r.left;
      expect(Math.abs(ink+(i === 7 ? .75*r.em : 0)),r.text).toBeLessThan(1);
    }
    return result;
  }
  await page.goto('/writer/'+id);
  const rows = editor.locator('p');
  stages.initial = await measure(rows,false);
  await rows.nth(3).evaluate(p => {
    (p.closest('[contenteditable=true]') as HTMLElement).focus();
    const n = document.createTreeWalker(p, NodeFilter.SHOW_TEXT).nextNode()!;
    document.getSelection()!.collapse(n,n.textContent!.length);
  });
  await page.keyboard.insertText('Edit');
  await expect(rows.nth(3)).toContainText('LeadREdit');
  const saved = 'strict-logical-edited.docx';
  const data = await exportDocx(page,info,saved);
  await info.attach(saved,{body:data,contentType});
  id = await uploadDocx(request,headers,saved,data);
  await page.goto('/writer/'+id);
  stages.reopened = await measure(rows,true);
  const endpoint = '/api/v1/documents/'+id;
  const version = (await (await request.get(endpoint,{headers})).json()).data.version;
  for (const ext of ['html','pdf']) {
    const response = await request.post(endpoint+'/export/'+ext+'?expected_version='+version,{headers, timeout:60_000});
    expect(response.status(), response.ok() ? ext : await response.text()).toBe(200);
    const body = await response.body();
    await info.attach('logical.'+ext, {body, contentType:ext==='html'?'text/html':'application/pdf'});
    if (ext === 'html') {
      const html = await page.context().newPage();
      await html.setContent(body.toString('utf8'));
      stages.html = await measure(html.locator('p'),true);
      await html.close();
    }
  }
  await info.attach('browser-logical.json',{body:Buffer.from(JSON.stringify({stages,browser:browserName,browser_version:browser.version()})), contentType:'application/json'});
});

test('Writer aligns bidirectional body tabs before and after an edit @ui', async ({page, request, browserName, browser}, info) => {
  test.setTimeout(120_000);
  const auth = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Writer@12345');
  await signIn(page, auth);
  const headers = authHeaders(auth.token);
  const name = 'writer-body-tabs.docx';
  let id = await uploadDocx(request, headers, name, await readFile(join(__dirname, '../../crates/export/tests/fixtures', name)));
  const editor = page.getByRole('textbox', {name:'Document body', exact:true});
  const rows = editor.locator('p[data-writer-tabs]');
  const stages:Record<string,unknown> = {};
  async function positions(paragraphs: Locator) {
    await expect(paragraphs).toHaveCount(13);
    const report = await paragraphs.evaluateAll(async nodes => {
      await document.fonts.ready;
      await new Promise(resolve => requestAnimationFrame(resolve));
      return nodes.map(p => {
        const style = getComputedStyle(p);
        const rtl = style.direction === 'rtl';
        const box = p.getBoundingClientRect();
        const at = (x:number) => ((rtl ? box.right-x : x-box.left) + parseFloat(style.marginInlineStart)) * 0.75;
        const walker = document.createTreeWalker(p, NodeFilter.SHOW_TEXT);
        const glyphs:Array<[string,number,number]> = [];
        const lines: number[] = [];
        let bottom = -Infinity;
        const range = document.createRange();
        for (let node; (node = walker.nextNode());) {
          const text = node.textContent!;
          for (let i=0; i<text.length; i++) {
            if (/\s/.test(text[i])) continue;
            range.setStart(node,i); range.setEnd(node,i+1);
            const r = range.getBoundingClientRect();
            if (r.top >= bottom) lines.push(glyphs.length);
            bottom = r.bottom;
            glyphs.push([text[i], at(r.left), at(r.right)]);
          }
        }
        const leaders = Array.from(p.querySelectorAll<HTMLElement>('[data-writer-leader]'), e => e.dataset.writerLeader);
        range.selectNodeContents(p);
        return {text:range.toString(),rtl,glyphs,leaders,lines,
          cell:!!p.closest('td'), implicit:p.hasAttribute('data-writer-implicit')};
      });
    });
    for (const [i, {text,rtl,glyphs,lines,cell,implicit}] of report.entries()) {
      expect(cell).toBe(i >= 6);
      expect(implicit).toBe(i >= 6 && i <= 9);
      expect(rtl).toBe(i===1 || i===3 || i===9);
      if (i >= 6) {
        expect(lines, text).toEqual(i===12 ? [0,34] : [0]);
        expect(text.includes('\t')).toBe(i===10 || i===12);
        const mark = i===12 ? 'L' : i===8 ? 'k' : i===11 ? '9' : '.';
        const x = glyphs.find(([c]) => c === mark)![1];
        const want = i===12 ? 360 : i===11 ? 0 : 180;
        expect(Math.abs(x-want), JSON.stringify({text,x,want})).toBeLessThan(.6);
        continue;
      }
      let n=0;
      const anchors = text.split('\n').map(line => line.split('\t').map((part,j) => {
        const letters = glyphs.slice(n,n+part.length);
        n += part.length;
        const xs = letters.flatMap(([,l,r]) => [l,r]);
        if ((i<2 && j===4) || (i===3 && j===3)) return letters.find(([c])=>c==='.')![1];
        if (i===2 && j===2) return letters[2][1];
        if ((i<2 && j===2) || (i===5 && j===1)) return (Math.min(...xs)+Math.max(...xs))/2;
        const end = (i<2 && j===3) || (i===3 && j===1) || (i===5 && j===2);
        return end ? Math.max(...xs) : Math.min(...xs);
      }));
      const wanted = [[27,96,186,282,393],[27,96,186,282,393],[0,156,312],[0,105,216,340],[0,30,60],[0,189,360]][i];
      for (const line of anchors) {
        expect(line).toHaveLength(wanted.length);
        for (const [j,x] of line.entries()) expect(Math.abs(x-wanted[j]),JSON.stringify({text,line,wanted})).toBeLessThan(0.6);
      }
    }
    return report;
  }
  for (const state of ['initial','edited']) {
    await page.goto('/writer/'+id);
    stages[state] = await positions(rows);
    if (state === 'edited') break;
    await rows.nth(2).evaluate(p => {
      const walker = document.createTreeWalker(p, NodeFilter.SHOW_TEXT);
      for (let n; (n=walker.nextNode());) {
        if (n.textContent === 'ABC') {
          (p.closest('[contenteditable=true]') as HTMLElement).focus();
          document.getSelection()!.collapse(n,3);
          return;
        }
      }
      throw Error('Missing editable tab field');
    });
    await page.keyboard.insertText('DEF');
    await expect(rows.nth(2)).toContainText('ABCDEF');
    const download = 'body-tabs-edited.docx';
    const data = await exportDocx(page, info, download);
    await info.attach(download, {body:data,contentType});
    id = await uploadDocx(request,headers,download,data);
  }
  const endpoint = '/api/v1/documents/'+id;
  const version = (await (await request.get(endpoint,{headers})).json()).data.version;
  for (const ext of ['html','pdf']) {
    const response = await request.post(endpoint+'/export/'+ext+'?expected_version='+version,{headers, timeout:60_000});
    expect(response.status(),response.ok() ? ext : await response.text()).toBe(200);
    const body = await response.body();
    await info.attach('body-tabs.'+ext, {body, contentType:ext==='html'?'text/html':'application/pdf'});
    if (ext === 'html') {
      const html = await page.context().newPage();
      await html.setContent(body.toString('utf8'));
      stages.html = await positions(html.locator('p[data-writer-tabs]'));
      await html.close();
    }
  }
  await info.attach('browser-tabs.json',{body:Buffer.from(JSON.stringify({stages,browser:browserName,browser_version:browser.version()})), contentType:'application/json'});
});

test('Writer reviews mixed numbering across interrupted lists and DOCX reload @ui',
  async ({page,request,browser,browserName}, info) => {
    test.setTimeout(180_000);
    const auth = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Writer@12345');
    const headers = authHeaders(auth.token);
    await signIn(page, auth);
    const source = 'writer-list-overrides.docx';
    const bytes = await readFile(join(__dirname, '../../crates/export/tests/fixtures', source));
    const original = await uploadDocx(request,headers,source,bytes);
    const editor = page.getByRole('textbox', {name:'Document body',exact:true});
    const paragraphs = editor.locator('[data-writer-list-text]');
    const expectations = {
      pending: ['I.', 'I-E', '1.5.8', '•', '•', 'I-F', '1.6.9', '•', 'I.', 'I.c', '1.3.2', '1.6.10', 'II.', 'II-G', '2.7.8', '•', '1.3.3'],
      accepted: ['I.', 'I-E', '•', '•', 'I-F', '1.6.8', '•', 'I.', 'I.c', '1.3.2', '1.6.9', 'II.', 'II-G', '2.7.8', '•', '1.3.3'],
      rejected: ['I.', 'I-E', '1.5.8', '•', '•', '1.5.9', '•', 'I.', 'I.c', '1.3.2', '1.5.10', 'II.', 'II-F', '2.6.8', '•', '1.3.3'],
    };
    const stages:Record<string,string[]> = {};
    const geometry:Record<string,number[][]> = {};
    const lines = () => paragraphs.evaluateAll(nodes => nodes.map(p => p.textContent!.replace(/\s/g,'')));
    const button = (name:string) => page.getByRole('button', {name,exact:true});
    let id = original;
    await page.goto('/writer/' + id);
    for (const stage of ['pending','accepted','rejected'] as const) {
      const text = Array.from({length:17}, (_,i) => 'item'+i);
      if (stage !== 'pending') {
        if (stage === 'rejected') {
          id = original;
          await page.goto('/writer/' + original);
        }
        const left = stage === 'accepted' ? 1 : 4;
        text.splice(left,2,text[left]+text[left+1]);
        await button('Changes').click();
        await button((stage === 'accepted' ? 'Accept' : 'Reject') + ' all tracked changes').click();
        await expect.poll(async () => {
          const reply = await request.get('/api/v1/documents/'+id, {headers});
          return (await reply.json()).data.content.professional.revisions.length;
        }).toBe(0);
      }
      const expected = expectations[stage].map((label,i) => label + text[i]);
      await expect.poll(lines).toEqual(expected);
      const name = 'list-'+stage+'.docx';
      const docx = await exportDocx(page,info,name);
      await info.attach(name,{body:docx,contentType});
      id = await uploadDocx(request,headers,name,docx);
      await page.goto('/writer/' + id);
      await expect.poll(lines).toEqual(expected);
      stages[stage] = await lines();
      geometry[stage] = await paragraphs.evaluateAll(async nodes => {
        await document.fonts.ready;
        return nodes.map(p => {
          const range = document.createRange();
          const marker = p.querySelector('[data-writer-numbering]')!;
          const run = p.querySelector('[data-writer-run]')!;
          const style = getComputedStyle(marker);
          const rtl = getComputedStyle(p).direction === 'rtl';
          const raw = marker.textContent!;
          const length = raw.trimEnd().length;
          const glyphs = (marker.firstElementChild || marker).firstChild!;
          range.setStart(glyphs,0);
          range.setEnd(glyphs,length);
          const label = range.getBoundingClientRect();
          const body = run.getBoundingClientRect();
          return [rtl ? label.right - body.right : body.left - label.left,
            rtl ? label.left - body.right : body.left - label.right,
            label.top,label.bottom,body.top,body.bottom,
            Number(rtl), Number(style.fontWeight), Number(style.fontStyle === 'italic'),
            raw.charCodeAt(length) || 0, Number(getComputedStyle(run).fontWeight),
            Number(getComputedStyle(run).fontStyle === 'italic')];
        });
      });
      for (const [i,row] of geometry[stage].entries()) {
        const [width,gap,y0,y1,top,bottom,rtl,weight,italic,suffix,bodyWeight,bodyItalic] = row;
        const label = expectations[stage][i];
        const letter = label.includes('-');
        expect([rtl,weight,italic,bodyWeight,bodyItalic],label)
          .toEqual([Number(label === 'I.c'),letter ? 700 : 400,Number(letter),400,0]);
        expect(gap,label).toBeGreaterThanOrEqual(-0.1);
        expect(Math.abs(y0+y1-top-bottom),label).toBeLessThan(bottom-top);
        if (label === '•') {
          expect(suffix).toBe(0);
          expect(gap).toBeLessThan(0.2);
        } else if (label === 'I.' || label === 'II.') {
          expect(suffix).toBe(32);
          expect(gap).toBeGreaterThan(1);
          expect(gap).toBeLessThan(9);
        } else {
          expect(suffix).toBe(9);
          // The six-character decimal label can cross the first stop in a wider UI font.
          const ink = (width-gap)*0.75;
          const stops: Record<string,number[]> = {
            item9:[3,9,48], item10:[4,11,21,43.5,60], item11:[6,14,26,36,72],
            item13:[18,54], item16:[4,11,12,17,21,57],
          };
          const pt = (stops[text[i]] ?? (letter ? [18,36] : [36,72])).find(p => p >= ink + 1)!;
          expect(width * 0.75,JSON.stringify({label,ink,gap})).toBeCloseTo(pt,0);
        }
      }
      if (stage !== 'pending') {
        const pdf = await request.post('/api/v1/documents/'+id+'/export/pdf',{headers,timeout:60_000});
        expect(pdf.status()).toBe(200);
        await info.attach('list-'+stage+'.pdf',{body:await pdf.body(),contentType:'application/pdf'});
      }
    }
    await info.attach('browser-list.json',{contentType:'application/json',
      body:JSON.stringify({browser:browserName,browser_version:browser.version(),stages,geometry})});
  });

test('Writer mixed paper sizes and parity survive a manual break and reload @ui', async ({ page, request, browser, browserName }, info) => {
  test.setTimeout(180_000);
  const { headers, url, editor } = await openWriterSample(page, request, 'folios');
  const readPages = () => editor.evaluate(root => {
    const paragraphs = Array.from(root.querySelectorAll(':scope > p'));
    let previous: DOMRect | undefined;
    return Array.from(document.querySelectorAll('.writer-physical-page'), sheet => {
      const box = sheet.getBoundingClientRect();
      const size = [box.width, box.height].map(value => Math.round(value * .75));
      if (previous && (Math.abs(previous.bottom - box.top) > 1 ||
          Math.abs(previous.left + previous.right - box.left - box.right) > 2)) throw Error('misaligned page');
      previous = box;
      const content = paragraphs.filter(p => {
        const { top } = p.getBoundingClientRect();
        return top >= box.top && top < box.bottom;
      });
      const header = sheet.querySelector('.writer-page-header')?.textContent;
      const footer = sheet.querySelector('.writer-page-footer')?.textContent;
      if (sheet.hasAttribute('data-parity-blank') && !content.length && !header && !footer) return { size, blank: true };
      const body = content.map(p => {
        const rect = p.getBoundingClientRect();
        const x = Math.round(rect.left - box.left), y = Math.round(rect.top - box.top);
        return Math.abs(x - 56) <= 1 && Math.abs(y - 80) <= 1 ? p.textContent : [p.textContent, x, y];
      });
      return { size, header, body: body.length === 1 ? body[0] : body, footer };
    });
  });
  const check = async (stage: 'original' | 'split' | 'reopened', documentUrl = url) => {
    const response = await request.post(documentUrl + '/export/pdf', { headers, timeout: 60_000 });
    expect(response.status()).toBe(200);
    const pdf = await response.body();
    await info.attach('folios-' + stage + '.pdf', { body: pdf, contentType: 'application/pdf' });
    const expected = JSON.parse(execFileSync(python, ['-B', '-c',
      'import json,sys,pymupdf,writer_folios as f; pdf=pymupdf.open(stream=sys.stdin.buffer.read(),filetype="pdf"); ' +
      'print(json.dumps(f.contents(pdf,False,split=sys.argv[1]!="original")["sheets"]))', stage],
      { input: pdf, cwd: join(__dirname, '../../crates/export/tests') }).toString());
    await expect.poll(readPages).toEqual(expected);
    return readPages();
  };
  const original = await check('original');
  await insertPageBreak(page, editor, url, 'Cover', 2, false);
  const split = await check('split');
  await page.reload();
  await expect.poll(readPages).toEqual(split);
  const reloaded = await readPages();
  const saved = (await (await request.get(url, { headers })).json()).data.content;
  expect(saved.body.filter((b: any) => b.type === 'PageBreak')).toHaveLength(5);
  const sections = saved.professional.sections;
  expect(sections.map((s: any) => [s.start_block, s.layout.break_kind])).toEqual([[5,'oddPage'],[8,'evenPage']]);
  const name = 'folios-split.docx';
  const buffer = await exportDocx(page, info, name);
  await info.attach(name, { body: buffer, contentType });
  const id = await uploadDocx(request, headers, name, buffer);
  await page.goto('/writer/' + id);
  const reopened = await check('reopened', '/api/v1/documents/' + id);
  expect(reopened).toEqual(split);
  await info.attach('browser-folios.json', { contentType: 'application/json',
    body: JSON.stringify({ browser: browserName, browser_version: browser.version(),
      pages: { original, split, reloaded, reopened } }) });
});

for (const [sample, title, cell, value] of [
  ['crossrefs','numbered paragraphs',0,'Lea'],
  ['references','IF references',0,'120'],
  ['ranges','table ranges and relative positions',3,'20'],
] as const) test('Writer body page counts resolve ' + title + ' through edits and DOCX reimport @ui', async ({page, request, browser, browserName}, info) => {
  const {url, editor, headers} = await openWriterSample(page, request, 'folio-' + sample);
  const check = async (count: number, changed = false) => {
    const fields = editor.locator('[data-writer-field]');
    await expect(page.locator('.writer-physical-page')).toHaveCount(count);
    if (sample === 'crossrefs') {
      // Reload may restore the scroll position while gaps are measured.
      // Each short page must still have one positive-height spacer.
      const breaks = editor.locator('.writer-page-break');
      await expect.poll(() => breaks.evaluateAll(nodes =>
        nodes.map(node => node.getBoundingClientRect().height > 0))).toEqual(Array(count - 1).fill(true));
      await expect(fields).toHaveText([
        'Part 2.a) below', 'a) below', 'a) above', 'Part 2.a) above', '2.a)', changed ? 'Lea' : 'Leaf',
      ]);
    } else if (sample === 'references') {
      await expect(fields).toHaveText([
        count === 3 ? 'Three' : 'Other', 'Orange', 'High', changed ? 'Changed' : 'Double', String(count),
      ]);
      await expect(page.locator('.writer-page-header')).toHaveText(Array(count).fill('Long'));
      await expect(page.locator('.writer-page-footer')).toHaveText(Array(count).fill('Citrus'));
    } else {
      await expect(fields).toHaveText(changed
        ? ['below','23','20','24','4','32','above','32','40','46','92','23']
        : ['below','5','20','6','4','14','above','14','4','10','92','5']);
    }
    await expect(editor).not.toContainText(/99[1-7]/);
    return fields.allTextContents();
  };
  const original = await check(3);
  await insertPageBreak(page, editor, url, 'Fourth', 4, false);
  const split = await check(4);
  const saved = page.waitForResponse(r => r.request().method() === 'PUT' && new URL(r.url()).pathname === url &&
    r.request().postData()?.includes('"text":"' + value + '"') === true);
  if (sample === 'crossrefs') {
    await editEnd(page, editor.locator('[data-writer-list-text] [data-writer-run]').filter({hasText: /^Leaf$/}), 'Backspace');
  } else {
    await editEnd(page, editor.locator('td').nth(cell).locator('[data-writer-run]'), '0');
  }
  expect((await saved).ok()).toBeTruthy();
  const edited = await check(4, true);
  if (sample === 'crossrefs') {
    await editor.locator('.writer-page-break').last().evaluate(el => el.scrollIntoView({block:'end'}));
  }
  await page.reload();
  const reloaded = await check(4, true);
  const name = sample + '-edited.docx';
  const buffer = await exportDocx(page, info, name);
  await info.attach(name, { body:buffer, contentType });
  const id = await uploadDocx(request, headers, name, buffer);
  await page.goto('/writer/' + id);
  const reopened = await check(4, true);
  await info.attach('browser-' + sample + '.json', {contentType:'application/json',
    body:JSON.stringify({browser:browserName, browser_version:browser.version(),
      stages:{original, split, edited, reloaded, reopened}})});
});

test('Writer body page counts with tracked breaks inside a long paragraph @ui', async ({page, request}) => {
  const {editor, url, headers} = await openWriterSample(page, request, 'folio-break-flow');
  const words = ['N','M','S'].map(prefix =>
    Array.from({length:224}, (_, i) => prefix + String(i).padStart(3,'0')).join(' '));
  const verify = async (pending: boolean) => {
    await expect(editor.locator(':scope > p')).toHaveCount(1);
    await expect(editor.locator('[data-writer-run-break="page"]')).toHaveCount(pending ? 2 : 0);
    const read = () => editor.evaluate((root, words) => {
      const pages = Array.from(document.querySelectorAll('.writer-physical-page'), n => n.getBoundingClientRect());
      const seen = new Set<number>();
      const range = document.createRange();
      const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
      const starts: number[] = [];
      let text = '', previous = -1;
      while (walker.nextNode()) {
        const node = walker.currentNode;
        text += node.textContent;
        range.selectNodeContents(node);
        for (const r of range.getClientRects()) {
          if (!r.width) continue;
          const i = pages.findIndex(page => r.top >= page.top + 79 && r.bottom <= page.bottom - 79);
          if (i < 0 || i < previous) return {fault:'line in margin or out of order'};
          if (i !== previous) starts.push(Math.round(r.top - pages[i].top));
          previous = i;
          seen.add(i);
        }
      }
      if (text !== words.join('')) return {fault:'text changed'};
      if (seen.size !== pages.length || pages.length < 4) return {fault:'missing content page'};
      // Each insertion belongs to a run within this same editable paragraph.
      // Its spacer must end at the next page’s printable top.
      const breaks = Array.from(root.querySelectorAll('[data-writer-run-break="page"]'));
      for (const marker of breaks) {
        const rect = marker.getBoundingClientRect();
        const next = pages.findIndex(page => Math.abs(rect.bottom - page.top - 80) <= 1);
        if (next < 1 || rect.top > pages[next-1].bottom - 79 || rect.top < pages[next-1].top + 80)
          return {fault:'misplaced break'};
      }
      return {starts};
    }, words);
    await expect.poll(async () => (await read()).fault).toBeUndefined();
    const {starts} = await read();
    await expect(page.locator('.writer-page-header')).toHaveText(starts!.map((_,i) => 'Title'+(i+1)));
    return starts!;
  };
  const before = await verify(true);
  await page.reload();
  expect(await verify(true)).toEqual(before);
  await page.getByRole('button', {name:'Changes', exact:true}).click();
  await page.getByRole('button', {name:'Reject all tracked changes', exact:true}).click();
  await expect.poll(async () => {
    const content = (await (await request.get(url,{headers})).json()).data.content;
    return content.professional.revisions?.length ?? 0;
  }).toBe(0);
  const after = await verify(false);
  expect(after.length).toBeLessThanOrEqual(before.length);
  await page.reload();
  expect(await verify(false)).toEqual(after);
});

test('Writer body page counts inside nested tables with merged headers @ui',
  async ({page, request, browser, browserName}, info) => {
    test.setTimeout(120_000);
    const {url, editor, headers} = await openWriterSample(page, request, 'folio-tables');
    const verify = async (edited: boolean) => {
      const key = edited ? 'C00!' : 'C00';
      await expect(editor.locator('table')).toHaveCount(4);
      await expect(editor.locator('td[rowspan="3"]')).toHaveText(['X00','A00',key,'B00']);
      await expect(page.locator('.writer-repeat').filter({hasText:key}).first()).toBeVisible();
      const sample = await editor.evaluate((root, key) => {
        const sheets = Array.from(document.querySelectorAll('.writer-physical-page'), n => n.getBoundingClientRect());
        const pageOf = (r: DOMRect) => sheets.findIndex(p => r.top >= p.top+79 && r.bottom <= p.bottom-79) + 1;
        const issues: string[] = [];
        const pageRows: Record<string,number[]> = {};
        const copies: Record<string,number[]> = {};
        const stages: Record<string,Map<number,DOMRect>> = {};
        const labels = Array.from(document.querySelectorAll('.writer-repeat'));
        for (const table of root.querySelectorAll('table')) {
          const name = table.rows[0].cells[0].textContent![0];
          const title = name === 'C' ? key : name+'00';
          const source = table.getBoundingClientRect();
          const heads = stages[name] = new Map<number,DOMRect>();
          for (const copy of labels.filter(n => n.textContent?.startsWith(name))) {
            const r = copy.getBoundingClientRect(), n = pageOf(r);
            const parent = name === 'X' ? undefined : stages[name === 'C' ? 'A' : 'X'].get(n);
            const top = name === 'X' ? sheets[n-1]?.top + 80 : parent?.bottom;
            if (!n || !top || Math.abs(r.top - top) > 1.5 || heads.has(n) ||
                Math.abs(r.left - source.left) > 1 || Math.abs(r.width - source.width) > 1 ||
                copy.textContent !== title + name+'Head0'+name+'Head1' ||
                copy.querySelector('td')?.rowSpan !== 2 || copy.querySelectorAll('tr').length !== 2 ||
                !copy.hasAttribute('inert')) issues.push(name+' header on '+n);
            heads.set(n,r);
          }
          const rows = pageRows[name] = Array.from(table.rows, (row,i) => {
            const r = row.getBoundingClientRect(), n = pageOf(r);
            const split = (name === 'X' && i === 4) || (name === 'A' && i === 9);
            if (split ? n !== 0 : !n) issues.push(name+i+' row spans '+r.top+'..'+r.bottom);
            if (!split && n) {
              for (const ancestor of [name, ...(name === 'X' ? [] : ['X']), ...(name === 'C' ? ['A'] : [])]) {
                const h = stages[ancestor].get(n);
                if (h && r.top < h.bottom - 1.5) issues.push(name+i+' under '+ancestor+' on '+n);
              }
              if (i >= 2 && row.querySelector('[data-writer-field]')?.textContent !== String(n))
                issues.push(name+i+' page field on '+n);
            }
            return n;
          });
          const first = rows[0], last = rows.at(-1)!;
          copies[name] = [...heads.keys()];
          if (rows[1] !== first || rows[2] !== first || last <= first || heads.size !== last-first ||
              [...heads.keys()].some((n,i) => n !== first+1+i)) issues.push(name+' coverage '+[first,last,...heads.keys()]);
        }
        const range = document.createRange(), walker = document.createTreeWalker(root,NodeFilter.SHOW_TEXT);
        const pages = new Set<number>();
        while (walker.nextNode()) {
          range.selectNodeContents(walker.currentNode);
          for (const r of range.getClientRects()) {
            if (!r.width) continue;
            const n = pageOf(r);
            if (!n) issues.push('margin '+walker.currentNode.textContent);
            pages.add(n);
            for (const heads of Object.values(stages)) {
              const h = heads.get(n);
              if (h && r.top < h.bottom - 1 && r.bottom > h.top + 1 &&
                  r.left < h.right && r.right > h.left) issues.push('overlap '+walker.currentNode.textContent);
            }
          }
        }
        if (pages.size !== sheets.length) issues.push('empty page');
        return {count:sheets.length, rows:pageRows, copies, key, issues};
      }, key);
      expect(sample.issues).toEqual([]);
      expect(Object.fromEntries(Object.entries(sample.rows).map(([k,v]) => [k,v.length]))).toEqual({X:12,A:33,B:20,C:24});
      await expect(editor.locator('[data-writer-field]')).toHaveCount(80);
      await expect(editor.locator('[data-writer-field]').last()).toHaveText(String(sample.count));
      const numbers = Array.from({length:sample.count}, (_,i) => i+1);
      await expect(page.locator('.writer-page-header')).toHaveText(numbers.map(i => 'Top'+i));
      await expect(page.locator('.writer-page-footer')).toHaveText(numbers.map(i => 'Bottom'+i));
      return sample;
    };
    const printTable = async (stage: string) => {
      const pdf = await request.post(url+'/export/pdf',{headers, timeout:60_000});
      expect(pdf.status()).toBe(200);
      await info.attach('tables-'+stage+'.pdf',{body:await pdf.body(), contentType:'application/pdf'});
    };
    const original = await verify(false);
    await printTable('original');
    const saved = page.waitForResponse(r => r.request().method() === 'PUT' && new URL(r.url()).pathname === url &&
      r.request().postData()?.includes('C00!') === true);
    await editEnd(page, editor.locator('[data-writer-run]').filter({hasText:/^C00$/}), '!');
    expect((await saved).ok()).toBeTruthy();
    const edited = await verify(true);
    await page.reload();
    const reloaded = await verify(true);
    expect(reloaded).toEqual(edited);
    await printTable('edited');
    const name = 'tables-saved.docx';
    const buffer = await exportDocx(page,info,name);
    await info.attach(name,{body:buffer,contentType});
    const id = await uploadDocx(request,headers,name,buffer);
    await page.goto('/writer/'+id);
    const reopened = await verify(true);
    expect(reopened).toEqual(edited);
    await info.attach('browser-tables.json',{contentType:'application/json',
      body:JSON.stringify({browser:browserName,browser_version:browser.version(),stages:{original,edited,reloaded,reopened}})});
  });

test('Writer body page counts flow across long paragraphs, merged rows and repeated headers @ui',
  async ({page, request, browser, browserName}, info) => {
    const {url, editor, headers} = await openWriterSample(page, request, 'folio-flow');
    const first = editor.locator(':scope > p').first().locator('[data-writer-run]').first();
    const words = Array.from({length:320}, (_, i) => 'W' + String(i).padStart(3,'0'));
    const check = async (start: number) => {
      await expect(first).toHaveText(words.slice(start).join(' '));
      await expect(editor.locator(':scope > p')).toHaveCount(2);
      await expect(editor.locator('.writer-page-break')).toHaveCount(0);
      await expect(editor.locator('tr')).toHaveCount(32);
      await expect(editor.locator('td[rowspan="3"]')).toHaveText('Key07');
      await expect(page.locator('.writer-repeat').first()).toBeVisible();
      return editor.evaluate(root => {
        const pages = Array.from(document.querySelectorAll('.writer-physical-page'), p => p.getBoundingClientRect());
        const pageOf = (r: DOMRect) => pages.findIndex(p => r.top >= p.top + 79 && r.bottom <= p.bottom - 79) + 1;
        const faults: string[] = [];
        const lines = new Set<number>();
        const bounds = pages.map(() => [Infinity, -Infinity]);
        const table = root.querySelector('table')!;
        const repeats = Array.from(document.querySelectorAll('.writer-repeat'));
        const range = document.createRange();
        const firstPage = pageOf(table.rows[0].getBoundingClientRect());
        const lastPage = pageOf(table.rows[31].getBoundingClientRect());
        for (const p of root.querySelectorAll('p')) {
          const walker = document.createTreeWalker(p, NodeFilter.SHOW_TEXT);
          while (walker.nextNode()) {
            range.selectNodeContents(walker.currentNode);
            for (const r of range.getClientRects()) {
              if (!r.width) continue;
              const n = pageOf(r);
              if (!n) faults.push('margin ' + walker.currentNode.textContent?.slice(0,10) + ' at ' + (r.top - pages[0].top));
              lines.add(n);
              if (n) {
                bounds[n-1][0] = Math.min(bounds[n-1][0], r.top - pages[n-1].top);
                bounds[n-1][1] = Math.max(bounds[n-1][1], r.bottom - pages[n-1].top);
              }
              if (table.contains(p) && n > firstPage && r.top < (repeats[n-firstPage-1]?.getBoundingClientRect().bottom ?? Infinity) - 1)
                faults.push('under header ' + n);
            }
          }
        }
        for (const [i, row] of Array.from(table.rows).entries()) {
          const n = pageOf(row.getBoundingClientRect());
          if (!n && i !== 19) faults.push('split row ' + i);
          if (i >= 7 && i <= 9 && n !== pageOf(table.rows[7].getBoundingClientRect())) faults.push('split merge');
        }
        repeats.forEach((node, i) => {
          const r = node.getBoundingClientRect(), n = firstPage + i + 1;
          if (!node.hasAttribute('inert') || node.textContent !== 'HeadingNumber' || pageOf(r) !== n ||
              Math.abs(r.top - pages[n-1].top - 80) > 1) faults.push('bad header ' + n);
        });
        const fields = root.querySelectorAll('[data-writer-field]');
        fields.forEach((node, i) => {
          const n = i === 1 ? pages.length : pageOf(node.getBoundingClientRect());
          if (node.textContent !== String(n)) faults.push('field ' + i + ' ' + node.textContent + ' expected ' + n);
        });
        if (fields.length !== 34 || repeats.length !== lastPage - firstPage || firstPage < 2 ||
            lastPage - firstPage < 3 || lines.size !== pages.length) faults.push('counts ' +
              [fields.length, repeats.length, firstPage, lastPage, lines.size, pages.length]);
        return {count:pages.length, faults, bounds:bounds.map(pair => pair.map(Math.round)),
          headers:repeats.map(node => pageOf(node.getBoundingClientRect())),
          fields:Array.from(fields, f => Number(f.textContent)), rows:Array.from(table.rows, r => pageOf(r.getBoundingClientRect()))};
      });
    };
    const verify = async (start: number) => {
      await expect.poll(async () => (await check(start)).faults).toEqual([]);
      const sample = await check(start);
      const labels = Array.from({length:sample.count}, (_, i) => i+1);
      await expect(page.locator('.writer-page-header')).toHaveText(labels.map(i => 'Top' + i));
      await expect(page.locator('.writer-page-footer')).toHaveText(labels.map(i => 'Bottom' + i));
      return sample;
    };
    const original = await verify(0);
    const saved = page.waitForResponse(r => r.request().method() === 'PUT' && new URL(r.url()).pathname === url &&
      r.request().postData()?.includes('W160 W161') === true);
    await first.evaluate(run => {
      (run.closest('[contenteditable=true]') as HTMLElement).focus();
      const node = run.firstChild!;
      document.getSelection()!.setBaseAndExtent(node, 0, node, node.textContent!.indexOf('W160'));
    });
    await page.keyboard.press('Backspace');
    expect((await saved).ok()).toBeTruthy();
    const edited = await verify(160);
    expect(edited.count).toBeLessThan(original.count);
    await page.reload();
    const reloaded = await verify(160);
    expect(reloaded).toEqual(edited);
    const name = 'flow-saved.docx';
    const buffer = await exportDocx(page, info, name);
    await info.attach(name, {body:buffer, contentType});
    const id = await uploadDocx(request, headers, name, buffer);
    await page.goto('/writer/' + id);
    const reopened = await verify(160);
    expect(reopened).toEqual(edited);
    await info.attach('browser-flow.json', {contentType:'application/json',
      body:JSON.stringify({browser:browserName, browser_version:browser.version(),
        stages:{original, edited, reloaded, reopened}})});
  });

test('Writer body page counts bind running SEQ to physical pages @ui', async ({page, request}) => {
  const {url, editor} = await openWriterSample(page, request, 'folio-running');
  const check = async (split: boolean) => {
    const headers = ['HIV/08-4', 'HVI/09-6', 'HVI/10-6'];
    const footers = ['F8', 'F12', 'F12'];
    headers.push(...(split ? ['HVI/01-6','HXII/02-12','HXIII/03-13'] : ['HVII/01-7','HVIII/02-8']));
    footers.push(...(split ? ['F12','F24','F26'] : ['F14','F16']));
    await expect(editor.locator('[data-writer-field]')).toHaveText(
      split ? ['4','5','6','Reset12','13'] : ['4','5','6','Next7','8']);
    await expect(page.locator('.writer-page-header')).toHaveText(headers);
    await expect(page.locator('.writer-page-footer')).toHaveText(footers);
    const pages = page.locator('.writer-physical-page');
    await expect(pages).toHaveCount(split ? 7 : 6);
    await expect(pages.nth(3)).toHaveAttribute('data-parity-blank', '');
  };
  await check(false);
  await insertPageBreak(page, editor, url, 'Fourth', 4, false);
  await check(true);
  await page.reload();
  await check(true);
});

test('Writer shared notes restart on physical pages after editing @ui', async ({page,request},info) => {
  test.setTimeout(90_000);
  const auth = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Writer@12345');
  const headers = authHeaders(auth.token);
  await signIn(page, auth);
  const name = 'page-notes-shared.docx';
  const source = execFileSync(python,['-B',join(__dirname,'../../crates/export/tests/writer_pagination.py'),'--fixture',name.slice(0,-5)]);
  const editor = page.getByRole('textbox',{name:'Document body',exact:true});
  const check = async (edited:boolean) => {
    const refs = editor.locator('[data-writer-note]');
    await expect(refs).toHaveCount(6,{timeout:20_000});
    await expect.poll(() => refs.evaluateAll(nodes => {
      const sheets = Array.from(document.querySelectorAll('.writer-physical-page'), p => p.getBoundingClientRect().top);
      return nodes.map(node => [sheets.filter(top => top <= node.getBoundingClientRect().top).length,
        Number(node.getAttribute('data-writer-label'))]);
    })).toEqual(edited ? [[1,5],[1,6],[2,5],[2,6],[4,5],[4,6]] :
      [[1,5],[1,6],[1,7],[2,5],[3,5],[4,5]]);
  };
  const id = await uploadDocx(request,headers,name,source);
  await page.goto('/writer/'+id);
  await check(false);
  const version = async () => (await (await request.get('/api/v1/documents/'+id,{headers})).json()).data.version;
  const before = await version();
  await editEnd(page,editor.locator('[data-writer-run]').filter({hasText:'L00'}).first(),'\nOne\nTwo\nThree\nFour');
  await check(true);
  await expect.poll(version).toBeGreaterThan(before);
  const file = 'shared-notes-edited.docx';
  const saved = await exportSectionDocx(page,info,file);
  await page.goto('/writer/'+await uploadDocx(request,headers,file,saved));
  await check(true);
});

test('Writer body page counts distinguish continuous sections sharing a sheet @ui', async ({page, request}) => {
  test.setTimeout(120_000);
  const auth = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Writer@12345');
  const headers = authHeaders(auth.token);
  await signIn(page, auth);
  const tool = join(__dirname, '../../tests/office/probe_sections.py');
  const editor = page.getByRole('textbox', { name: 'Document body', exact: true });
  for (const name of ['shared', 'overflow', 'resize', 'single', 'signed']) {
    const buffer = execFileSync(python, ['-B', tool, '--fixture', name]);
    const id = await uploadDocx(request, headers, name + '.docx', buffer);
    await page.goto('/writer/' + id);
    const shared = name === 'shared';
    const signed = name === 'signed';
    const bands = signed ? ['HeadA/1/1/1'] : shared ? ['HeadA/1/1/4','HeadB/8/2/4','','HeadD/10/1/4'] :
      ['HeadA/1/1/2','HeadB/2/1/2'];
    const body = signed ? ['1/1/1','1/1/1'] : shared ? ['1/1/4','7/2/4','8/2/4','8/1/4','10/1/4'] :
      [...Array(name === 'overflow' ? 5 : 1).fill('1/1/2'), '2/1/2'];
    const pages = page.locator('.writer-physical-page');
    await expect(editor.locator('[data-writer-field]')).toHaveText(body.flatMap(s => s.split('/')), {timeout:30_000});
    await expect(pages).toHaveText(bands);
    await expect(pages.locator('.writer-page-header')).toHaveCount(bands.filter(Boolean).length);
    await sectionHtml(page, request, headers, id, body);
    if (shared) await expect(pages.nth(2)).toHaveAttribute('data-parity-blank','');
    await expect.poll(() => editor.locator('p:has([data-writer-field])').evaluateAll(rows => {
      const sheets = Array.from(document.querySelectorAll('.writer-physical-page'), el => el.getBoundingClientRect());
      return rows.map(row => {
        const rect = row.getBoundingClientRect();
        return sheets.findIndex(sheet => sheet.top <= rect.top && sheet.bottom >= rect.bottom) + 1;
      });
    })).toEqual(signed ? [1,1] : shared ? [1,1,2,2,4] : name === 'overflow' ? [1,1,1,1,1,2] : [1,2]);
    expect(await pages.evaluateAll(items => items.map(n => Math.round(n.getBoundingClientRect().width*.75))))
      .toEqual(bands.map((_, i) => i && name === 'resize' ? 420 : 360));
  }
});

test('Writer body page counts follow field positions at constant total @ui', async ({page, request}) => {
  test.setTimeout(120_000);
  const {url, editor, headers} = await openWriterSample(page, request, 'folio-locations');
  const checkExport = async (branch: string) => {
    const response = await request.post(url+'/export/html', {headers, timeout:60_000});
    const html = await response.text();
    expect(response.status(), response.ok() ? '' : html).toBe(200);
    const rows = await page.evaluate(source => {
      const doc = new DOMParser().parseFromString(source, 'text/html');
      return Array.from(doc.querySelectorAll('p'), p => p.textContent).filter(t => t?.includes('='));
    }, html);
    expect(rows).toEqual(['Here=VIII','Cell=82','Span=2','Start=21','Check='+branch,'End=28']);
  };
  const check = async (branch: string) => {
    await expect(editor.locator('[data-writer-field]')).toHaveText(['VIII', '82', '2', '21', branch, '28']);
    await expect(editor.locator('td [data-writer-field]')).toHaveText('82');
    await expect(page.locator('.writer-physical-page')).toHaveCount(4);
  };
  await check('Early');
  await checkExport('Early');
  await insertPageBreak(page, editor, url, 'Fourth', 4, false);
  await check('Late');
  await page.reload();
  await check('Late');
  await checkExport('Late');
});

test('Writer body page counts bind footnote and endnote fields in standalone HTML @ui', async ({page, request}) => {
  test.setTimeout(90_000);
  const auth = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Writer@12345');
  const headers = authHeaders(auth.token);
  const source = execFileSync(python, ['-B', join(__dirname, '../../tests/office/note_fields.py')]);
  const id = await uploadDocx(request, headers, 'note-fields.docx', source);
  const response = await request.post('/api/v1/documents/'+id+'/export/html', {headers, timeout:60_000});
  const html = await response.text();
  expect(response.status(), response.ok() ? '' : html).toBe(200);
  await page.setContent(html);
  const body = page.locator('body');
  await expect(body).not.toContainText('STALE');
  await expect(body).toContainText('Begin 40 / 9');
  await expect(body).toContainText('LastSheet 41 / 11');
  const notes = page.locator('.writer-notes > li');
  await expect(notes).toHaveCount(3);
  await expect(notes.nth(0)).toContainText('Small 9 / 3 / 17 / 1 / First');
  await expect(notes.nth(0).locator('td').last()).toHaveText('39');
  await expect(notes.nth(1)).toContainText('Other 10 / 3 / 2');
  await expect(notes.nth(2)).toContainText('Finish 11 / 3 / 17 / 1');
});

for (const [variant, title, before, after] of [
  ['bookmark', 'resolve named SEQ across a table and reload',
    ['8', 'X', '9', '10', '11', '10', '20', '11'], ['8', 'X', '9', '10', '11', '10', '20', '11']],
  ['nested', 'in nested formulas reflow without double counting',
    ['9', '026', '10', 'Long'], ['9', '028', '10', 'Long']],
  ['sequences', 'and SEQ references cross table cells after edits and reload',
    ['9', 'X', '11', '03 Fig 11', '6@11'], ['9', 'X', '11', '04 Fig 11', '6@11']],
  ['branch', 'select one SEQ branch after repagination',
    ['7', 'Next8', '8', '6@8', '9'], ['7', 'Reset20', '20', '6@20', '21']],
] as const) test('Writer body page counts ' + title + ' @ui', async ({page, request}) => {
  const {url, editor, headers} = await openWriterSample(page, request, 'folio-' + variant);
  const check = async (total: number) => {
    const labels = [...(total === 3 ? before : after)];
    await expect(editor.locator('[data-writer-field]')).toHaveText(labels);
    if (variant === 'sequences') await expect(editor.locator('td [data-writer-field]')).toHaveText('11');
    await expect(page.locator('.writer-physical-page')).toHaveCount(total);
    await expect(editor).not.toContainText(/99[1-7]/);
  };
  await check(3);
  await insertPageBreak(page, editor, url, 'Fourth', 4, false);
  await check(4);
  await page.reload();
  await check(4);
  if (variant === 'bookmark') {
    const prefix = editor.locator('td [data-writer-run]').filter({hasText: /^Cell=/});
    const saved = page.waitForResponse(r => r.request().method() === 'PUT' && new URL(r.url()).pathname === url &&
      r.request().postData()?.includes('Cell=🌙') === true);
    await editEnd(page, prefix, '🌙');
    expect((await saved).ok()).toBeTruthy();
    await expect(page.locator('.save-status')).toHaveText('All changes saved');
    await expect(editor.locator('td')).toHaveText('Cell=🌙10');
    const {professional} = (await (await request.get(url, {headers})).json()).data.content;
    expect(professional.bookmarks).toMatchObject([{name:'_RefTarget', start:{offset:6}, end:{offset:7}}]);
    await page.reload();
    await check(4);
    await expect(editor.locator('td')).toHaveText('Cell=🌙10');
  }
});

test('Writer body page counts follow parity, edits and DOCX reimport @ui', async ({page, request, browser, browserName}, info) => {
  test.setTimeout(120_000);
  const {headers, url, editor} = await openWriterSample(page, request, 'folio-body');
  const fields = editor.locator('[data-writer-field]');
  const stages: Record<string, string[]> = {};
  const bands: Record<string, unknown> = {};
  const check = async (stage: string, short: boolean) => {
    const labels = short ? ['04', 'IV'] : ['06', 'VI'];
    await expect(fields).toHaveText(labels);
    await expect(editor.locator('td [data-writer-field]')).toHaveText(labels[1]);
    await expect(fields.first()).toHaveCSS('font-weight', '700');
    await expect(page.locator('.writer-physical-page')).toHaveCount(short ? 4 : 6);
    await expect(page.locator('[data-parity-blank]')).toHaveCount(short ? 0 : 1);
    stages[stage] = await fields.allTextContents();
    const sheets = page.locator('.writer-physical-page:not([data-parity-blank])');
    await expect(sheets.locator('.writer-page-header > div:first-child')).toHaveText(Array(short ? 4 : 5).fill('Atlas\tNΩ文Z\tEast'));
    const rows = await sheets.evaluateAll(pages => pages.map(sheet => {
      const points = (value: string) => Math.round(parseFloat(value) * .75);
      const read = (row: Element, header: boolean) => {
        const style = getComputedStyle(row.querySelector('span')!);
        const box = getComputedStyle(row.parentElement!);
        const line = getComputedStyle(row);
        return [row.textContent, line.textAlign, style.color, points(style.fontSize), style.fontWeight, style.fontStyle,
          points(header ? box.paddingTop : box.paddingBottom), points(header ? line.marginBottom : line.marginTop),
          points(line.lineHeight), points(header ? line.marginLeft : line.marginRight), points(line.textIndent)];
      };
      const [title, head] = sheet.querySelectorAll('.writer-page-header > div');
      const [foot, signature] = sheet.querySelectorAll('.writer-page-footer > div');
      const total = head.querySelector('span:nth-child(4)')!;
      const style = getComputedStyle(total);
      const pageBox = sheet.getBoundingClientRect();
      const locate = (x: number) => Math.round((x - pageBox.left) * 360 / pageBox.width);
      const text = document.createTreeWalker(title, NodeFilter.SHOW_TEXT);
      const runs: Text[] = [];
      for (let node = text.nextNode(); node; node = text.nextNode()) {
        if (node.textContent?.trim()) runs.push(node as Text);
      }
      const boxes = runs.map(node => {
        const range = document.createRange();
        range.selectNodeContents(node);
        return range.getBoundingClientRect();
      });
      const positions = [boxes[0].left, (boxes[1].left + boxes[4].right) / 2, boxes[5].right,
        signature.querySelector('span')!.getBoundingClientRect().right].map(locate);
      const fonts = runs.slice(1, 5).map(t => getComputedStyle(t.parentElement!).fontFamily.split(',')[0].replace(/["']/g,''));
      const cs = getComputedStyle(runs[4].parentElement!);
      const bars = [title, signature].map(row => {
        const line = getComputedStyle(row, '::after');
        const offset = line.boxShadow.match(/(-?[\d.]+)px/);
        return offset && line.width === '1px' && line.position === 'absolute'
          ? points(getComputedStyle(row).marginLeft) + points(offset[1]) + 42 : null;
      });
      return [read(title, true), read(signature, false), total.textContent, style.color, style.fontWeight,
        positions, head.textContent, foot.textContent, fonts, points(cs.fontSize), cs.fontWeight, bars];
    }));
    for (const row of rows) {
      expect(row.slice(0, 6)).toEqual([
        ['Atlas\tNΩ文Z\tEast', 'left', 'rgb(140, 36, 56)', 13, '700', 'normal', 20, 3, 16, 18, -6],
        ['Ledger', 'right', 'rgb(32, 73, 130)', 11, '400', 'italic', 20, 4, 14, 12, 0],
        short ? '4' : '6', 'rgb(23, 108, 66)', '700', [54, 162, 282, 306]
      ]);
      expect(row.slice(8)).toEqual([['Arial','Times New Roman','SimSun','Courier New'], 10, '700', [102,162]]);
    }
    bands[stage] = rows;
  };
  const print = async (stage: string, actionUrl: string) => {
    const response = await request.post(actionUrl+'/export/pdf',{headers, timeout:60_000});
    expect(response.status()).toBe(200);
    await info.attach('body-count-'+stage+'.pdf', {body:await response.body(), contentType:'application/pdf'});
  };
  await check('original', false);
  await print('original', url);
  const {content, version} = (await (await request.get(url, {headers})).json()).data;
  expect(content.body[0].runs[0].text).toBe('First');
  expect(content.body[1].type).toBe('PageBreak');
  content.body.splice(0, 2);
  content.professional.sections[0].start_block -= 2;
  expect((await request.put(url, {headers, data:{content,expected_version:version}})).ok()).toBeTruthy();
  await page.reload();
  await check('short', true);
  const edit = editor.locator('[data-writer-run]').filter({hasText:/^Second\/!?$/});
  const saved = page.waitForResponse(r => r.request().method()==='PUT' && new URL(r.url()).pathname===url &&
    r.request().postData()?.includes('Second/!') === true);
  await editEnd(page, edit, '!');
  expect((await saved).ok()).toBeTruthy();
  await expect(page.locator('.save-status')).toHaveText('All changes saved');
  await page.reload();
  await expect(edit).toHaveText('Second/!', {timeout:30_000});
  await check('reloaded', true);
  const name = 'body-count-edited.docx';
  const copy = await exportDocx(page, info, name);
  await info.attach(name, {body:copy, contentType});
  const id = await uploadDocx(request, headers, name, copy);
  await page.goto('/writer/'+id);
  await expect(edit).toHaveText('Second/!', {timeout:30_000});
  await check('reopened', true);
  await print('reopened', '/api/v1/documents/'+id);
  await info.attach('browser-body-count.json', {contentType:'application/json',
    body:JSON.stringify({result:'passed', browser:browserName, browser_version:browser.version(), stages, bands})});
});

test.describe('Word field locale', () => {
  test.use({locale: 'de-DE'});
  test('Writer signed decimals follow importer preferences and survive DOCX reimport @ui',
    async ({page, request, browser, browserName}, info) => {
      test.setTimeout(120_000);
      const auth = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Writer@12345');
      await signIn(page, auth);
      const headers = authHeaders(auth.token);
      const preference = page.locator('.profile-section select');
      const open = async (name: string, saved = false) => {
        const path = info.outputPath(name + '.docx');
        if (!saved) await writeFile(path, execFileSync(python, ['-B','-c',
          'import sys,writer_folios;sys.stdout.buffer.write(writer_folios.source(sys.argv[1]))', name],
          {cwd: join(__dirname, '../../crates/export/tests')}));
        await page.goto('/files');
        const picker = page.waitForEvent('filechooser');
        await page.getByRole('button', {name:'Upload', exact:true}).click();
        const response = page.waitForResponse(r => r.url().endsWith('/api/v1/files/upload') && r.request().method() === 'POST');
        await chooseOffice(await picker, path);
        const result = await response;
        expect(result.status()).toBe(201);
        const data = (await result.json()).data;
        expect(data.document_id, JSON.stringify(data.diagnostics)).toBeTruthy();
        await page.goto('/writer/' + data.document_id);
        return data.document_id;
      };
      const check = async (id: string, comma: boolean) => {
        const model = (await (await request.get('/api/v1/documents/' + id, {headers})).json()).data.content;
        const symbols = model.professional.field_symbols;
        expect(symbols).toEqual(comma ? {decimal:',',list:';'} : {decimal:'.',list:','});
        const head = page.locator('.writer-page-header');
        const foot = page.locator('.writer-page-footer');
        await expect(head).toHaveText(comma
          ? ['H1.235,25','H1.236,25','H1.237,25','H1.238,25','H1.239,25']
          : ['D(0.50)','D(0.25)','Dzero','D+0.25','D+0.50']);
        await expect(foot).toHaveText(comma
          ? ['Early/05,0','Early/05,0','Late/05,0','Late/05,0','Late/05,0']
          : ['R0.20/0.4','R0.40/0.4','R0.60/0.4','R0.80/0.3','R1.00/0.3']);
        return {symbols,heads:await head.allTextContents(),feet:await foot.allTextContents()};
      };
      await page.goto('/profile');
      await expect(preference).toHaveValue('auto');
      expect(await page.evaluate(() => new Intl.NumberFormat().format(1.5))).toBe('1,5');
      const id = await open('folio-fallback');
      const automatic = await check(id, true);
      await page.goto('/profile');
      await preference.selectOption('dot-comma');
      await page.reload();
      await expect(preference).toHaveValue('dot-comma');
      const custom = await check(await open('folio-decimals'), false);
      await page.goto('/writer/' + id);
      const unchanged = await check(id, true);
      const name = 'fallback-saved.docx';
      const buffer = await exportDocx(page, info, name);
      await info.attach(name, {body:buffer, contentType});
      const reopened = await check(await open('fallback-saved', true), true);
      await info.attach('browser-region.json', {contentType:'application/json',
        body:JSON.stringify({browser:browserName,browser_version:browser.version(),
          automatic,custom,unchanged,reopened})});
    });
});

for (const [title, variant] of [
  ['Writer page pictures', 'pictures'],
  ['Writer conditional headers', 'conditional'],
  ['Writer page arithmetic', 'arithmetic'],
  ['Writer signed decimals', 'decimals'],
  ['Writer signed decimals with regional symbols', 'regional'],
]) test(title + ' update after a manual break and reload @ui', async ({ page, request }) => {
  const {headers, url, editor} = await openWriterSample(page, request, 'folio-' + variant);
  const check = async (split: boolean) => {
    const headers = page.locator('.writer-page-header');
    const footers = page.locator('.writer-page-footer');
    if (variant === 'regional') {
      const amounts = ['H1.235,25', 'H1.236,25', 'H1.237,25', 'H1.238,25', 'H1.239,25'];
      if (split) amounts.push('H1.240,25');
      await expect(headers).toHaveText(amounts);
      await expect(footers).toHaveText(amounts.map((_, i) =>
        (i < 2 ? 'Early' : 'Late') + (split ? '/06,0' : '/05,0')));
      await expect(editor).not.toContainText('991');
    } else if (variant === 'decimals') {
      const labels = ['D(0.50)', 'D(0.25)', 'Dzero', 'D+0.25', 'D+0.50'];
      if (split) labels.push('D+0.75');
      await expect(headers).toHaveText(labels);
      await expect(footers).toHaveText(split
        ? ['R0.17/0.4', 'R0.33/0.4', 'R0.50/0.4', 'R0.67/0.4', 'R0.83/0.4', 'R1.00/0.4']
        : ['R0.20/0.4', 'R0.40/0.4', 'R0.60/0.4', 'R0.80/0.3', 'R1.00/0.3']);
      await expect(editor).not.toContainText('Dzero');
    } else if (variant === 'arithmetic') {
      await expect(headers).toHaveText(split
        ? ['[Odd-1]', '[Even-2]', '[Odd-3]', '[Even-4]', '[Odd-5]', '[Even-6]']
        : ['[Odd-1]', '[Even-2]', '[Odd-3]', '[Even-4]', '[Odd-5]']);
      await expect(footers).toHaveText(split
        ? ['More-05/06','More-04/06','More-03/06','More-02/06','More-01/06','End/06']
        : ['More-04/06','More-03/06','More-02/06','More-01/04','End/04']);
      await expect(editor).not.toContainText('More-');
    } else if (variant === 'conditional') {
      await expect(headers).toHaveText(split
        ? ['[A&B-6]', '[Mid-2/6]', '[Mid-3/6]', '[Mid-4/6]', '[Mid-5/6]', '[Last-6]']
        : ['[A&B-5]', '[Mid-2/5]', '[Mid-3/5]', '[Mid-4/5]', '[Last-5]']);
      await expect(footers).toHaveText(split
        ? ['Long-3/1','Long-3/2','Long-3/3','Long-3/4','Long-3/5','Long-3/6']
        : ['Long-3/1','Long-3/2','Long-3/3','Short-2/4','Short-2/5']);
    } else {
      const labels = ['FIX+09.00.', 'FX+10.00.', 'FXI+11.00.', 'F12+12.00.', 'F13+13.00.'];
      if (split) labels.push('F14+14.00.');
      await expect(footers).toHaveText(labels);
      await expect(headers).toHaveText(labels.map((_, i) =>
        'P[A&B' + String(9+i).padStart(3, '0') + ']/of 0' + labels.length + '-S0' + (i < 3 || split ? 3 : 2) + '!'));
    }
    await expect(editor.locator('.writer-page-break')).toHaveCount(split ? 4 : 3);
    await expect(editor).not.toContainText('A&B');
  };
  await check(false);
  await insertPageBreak(page, editor, url, 'Fourth', 4, false);
  await check(true);
  await page.reload();
  await check(true);
  const saved = (await (await request.get(url, { headers })).json()).data.content;
  if (variant === 'regional') {
    expect(saved.professional.field_symbols).toEqual({decimal: ',', list: ';'});
  }
  expect(saved.body.filter((b: any) => b.type === 'PageBreak')).toHaveLength(4);
  expect(saved.professional.sections.map((s: any) => s.start_block)).toEqual([5]);
});

for (const [sample, title] of [
  ['grid', 'Writer table grid keeps omitted columns, nested links and row pagination through editing'],
  ['citations', 'Writer inline notes stay attached to runs in body and table cells after editing'],
  ['columns', 'Writer columns keep section gaps, column breaks and opposing floats after editing'],
  ['anchors', 'Writer anchors retain physical page placement, layered links and wrap contours'],
  ['pictures', 'Writer pictures keep inline order, anchors, crop and links through editing'],
]) test(title + ' @ui',
  async ({ page, request, browser, browserName }, info) => {
    test.setTimeout(120_000);
    const auth = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Writer@12345');
    const headers = authHeaders(auth.token);
    await signIn(page, auth);
    const name = 'writer-' + sample + '.docx';
    const source = await readFile(join(__dirname, '../../crates/export/tests/fixtures', name));
    const upload = (buffer: Buffer) => uploadDocx(request, headers, name, buffer);
    const id = await upload(source);
    const editor = page.getByRole('textbox', { name: 'Document body', exact: true });
    const table = editor.locator('table').first();
    const word = sample === 'columns' ? 'West' : sample === 'anchors' ? 'PaperTitle' : sample === 'pictures' ? 'RightText' : 'EditHere';
    const edit = editor.locator('[data-writer-run]').filter({ hasText: new RegExp('^' + word) });
    async function check(doc: string, edited: boolean) {
      await page.goto('/writer/' + doc);
      await expect(edit).toHaveText(word + (edited ? '!' : ''), { timeout: 30_000 });
      if (sample === 'citations') {
        const notes = editor.locator('[data-writer-note]');
        await expect(notes).toHaveCount(3);
        await expect(table.locator('[data-writer-note]')).toHaveCount(2);
        await expect.poll(() => notes.evaluateAll(nodes => nodes.map(node => [
          node.getAttribute('data-writer-note'), node.getAttribute('aria-label'),
          node.previousElementSibling?.textContent, node.nextElementSibling?.textContent,
          node.getAttribute('contenteditable'), node.getAttribute('data-writer-label'),
        ]))).toEqual([
          ['footnote', 'FirstNote[Foot badge]', edited ? 'EditHere!' : 'EditHere', 'After', 'false', 'IV'],
          ['endnote', 'LastNote[End badge]', 'Cell', 'Middle', 'false', 'B'],
          ['footnote', 'SecondNote', 'Middle', 'Tail', 'false', 'V'],
        ]);
        const preview = page.locator('.writer-note-preview');
        const image = preview.locator('img');
        for (const [i, alt] of ['Foot badge', 'End badge'].entries()) {
          if (i === 0) await notes.nth(i).hover();
          else await notes.nth(i).focus();
          await expect(image).toHaveAttribute('alt', alt);
          await expect.poll(() => image.evaluate((img: HTMLImageElement) => {
            const frame = img.parentElement!.getBoundingClientRect();
            return [img.naturalWidth, img.naturalHeight, frame.width, frame.height];
          })).toEqual([100, 80, 40, 32]);
          await expect(editor.locator('.writer-note-preview')).toHaveCount(0);
          if (i === 0) await page.mouse.move(0, 0);
          else await page.keyboard.press('Escape');
          await expect(preview).toHaveCount(0);
        }
        return;
      }
      if (sample === 'columns') {
        const groups = editor.locator('[data-writer-columns]');
        await expect(groups).toHaveCount(3);
        await expect(editor.locator('.writer-column-break')).toHaveCount(4);
        await expect.poll(() => groups.evaluateAll(sections => sections.map(section => {
          const style = getComputedStyle(section);
          const tracks = Array.from(section.querySelectorAll('[data-writer-track]'));
          const box = section.getBoundingClientRect();
          const rule = section.querySelector('.writer-column-break')!;
          const divider = getComputedStyle(rule).backgroundColor !== 'rgba(0, 0, 0, 0)';
          const gaps = tracks.slice(1).map((el,i) =>
            Math.round(el.getBoundingClientRect().left - tracks[i].getBoundingClientRect().right));
          const x = (el: Element) => el.getBoundingClientRect().left - box.left;
          const starts = Array.from(section.querySelectorAll('[data-writer-run]'))
            .filter(el => /^(West|East|Alpha|Bravo|Delta|Narrow|Wide)/.test(el.textContent || ''))
            .map(el => Math.round(x(el)));
          const floats = Array.from(section.querySelectorAll('[data-writer-picture]'), (frame, i) => {
            const range = document.createRange();
            range.setStart(frame.nextElementSibling!.firstChild!, 0);
            range.setEnd(frame.nextElementSibling!.firstChild!, 8);
            const line = range.getBoundingClientRect(), rect = frame.getBoundingClientRect();
            const inset = i ? box.right - rect.right : rect.left - box.left;
            return [Math.abs(Math.round(inset)), line.top < rect.bottom,
              i ? line.right < rect.left : line.left >= rect.right + 7];
          });
          return [gaps, divider, starts, floats];
        }))).toEqual([
          [[32], true, [0,368], [[0,true,true],[0,true,true]]],
          [[16,16], false, [0,240,480], []],
          [[24], false, [0,264], []],
        ]);
        return;
      }
      if (sample === 'anchors') {
        const anchors = editor.locator('[data-writer-picture]');
        await expect(anchors).toHaveCount(17);
        await expect.poll(() => anchors.evaluateAll(frames => {
          const paper = frames[0].closest('.writer-page')!.getBoundingClientRect();
          return frames.map((frame, i) => {
            const rect = frame.getBoundingClientRect();
            const x = Math.round(rect.left - paper.left);
            const y = Math.round(rect.top - paper.top - (i > 7 ? i - 1 : i)*480);
            if (i < 3 || i >= 7) return [x,y];
            const p = frame.parentElement!;
            const run = p.querySelector('[data-writer-run]:not([data-writer-picture])')!;
            const node = run.firstChild!;
            const line = (word:string) => {
              const range = document.createRange();
              const start = Math.max(0,(node.textContent || '').indexOf(word));
              range.setStart(node, start);
              range.setEnd(node, start+1);
              return range.getBoundingClientRect();
            };
            const first = line('Row0');
            const mid = line('Row4');
            const last = line('Row8');
            return [x,first.top >= rect.bottom,Math.round(first.left-rect.left),
              mid.left < first.left-15,Math.round(last.left-rect.left)];
          });
        })).toEqual([
          [238,184],[436,304],[128,120],
          [72,false,108,false,0],[72,false,108,true,0],[72,false,108,true,0],
          [72,true,0,false,0],[160,160],[160,160],
          [72,48],[436,304],[436,304],[72,48],
          [24,8],[544,432],[544,432],[24,8],
        ]);
        return;
      }
      if (sample === 'pictures') {
        const pictures = editor.locator('[data-writer-picture]');
        await expect(pictures).toHaveCount(2);
        for (const [i, name] of ['Inline','Floating'].entries()) {
          const frame = pictures.nth(i);
          await expect(frame).toHaveAttribute('href', 'https://example.org/' + name + '?a=1&b=2');
          const img = frame.locator('img');
          await expect(img).toHaveAttribute('alt', name);
          await expect.poll(() => img.evaluate((el:HTMLImageElement) => el.naturalWidth)).toBe(100);
          const box = await frame.evaluate(el => {
            const rect = (n:Element) => n.getBoundingClientRect();
            const r = rect(el), parent = rect(el.parentElement!), image = rect(el.firstElementChild!);
            const round = (v:number) => Math.round(v);
            return { frame:[round(r.width),round(r.height)],
              crop:[round(r.left-image.left),round(r.top-image.top),round(image.width),round(image.height)],
              origin:[round(r.left-parent.left),round(r.top-parent.top)],
              adjacent:[el.previousElementSibling?.textContent,el.nextElementSibling?.textContent] };
          });
          expect(box.frame).toEqual([100,112]);
          expect(box.crop).toEqual(i ? [60,32,200,160] : [40,16,200,160]);
          if (i) expect(box.origin).toEqual([144,48]);
          else expect(box.adjacent).toEqual(['LeftText',word + (edited ? '!' : '')]);
        }
        return;
      }
      await expect(table.locator('table td')).toHaveText(['InnerLeft', 'InnerLink']);
      const geometry = await table.evaluate((el: HTMLTableElement) => {
        const owner = el.rows[1].cells[1];
        const left = el.rows[2].cells[0].getBoundingClientRect();
        const right = el.rows[2].cells[1].getBoundingClientRect();
        const box = owner.getBoundingClientRect();
        return {
          span: [owner.colSpan, owner.rowSpan],
          cells: Array.from(el.rows, r => Array.from(r.cells, c => c.hasAttribute('data-writer-gap') ? 0 : c.colSpan)),
          aligned: Math.abs(box.left - left.right) < 1 && Math.abs(box.right - right.left) < 1,
          padding: [owner.style.paddingLeft, el.rows[2].cells[0].style.paddingLeft],
          keep: Array.from(el.rows, r => r.style.breakInside === 'avoid'),
        };
      });
      expect(geometry).toEqual({ span: [2, 2], cells: [[4], [0, 2, 0], [1, 1], [0, 3], [4], [4]],
        aligned: true, padding: ['0pt', '7pt'], keep: [true, false, false, false, true, false] });
    }
    await check(id, false);
    // Firefox can expose the input before the previous saved label repaints.
    // Bind the reload to this edit's response, even on a busy test host.
    const saved = page.waitForResponse(r => r.request().method() === 'PUT'
      && new URL(r.url()).pathname === '/api/v1/documents/' + id
      && r.request().postData()?.includes(word + '!') === true);
    await editEnd(page, edit, '!');
    expect((await saved).ok()).toBeTruthy();
    await expect(edit).toHaveText(word + '!');
    await expect(page.locator('.save-status')).toHaveText('All changes saved');
    await page.reload();
    await expect(edit).toHaveText(word + '!', { timeout: 30_000 });
    const edited = await exportDocx(page, info, sample + '-edited.docx');
    const reopened = await upload(edited);
    await check(reopened, true);
    const pdf = await request.post('/api/v1/documents/' + reopened + '/export/pdf', { headers, timeout: 60_000 });
    expect(pdf.status()).toBe(200);
    await info.attach(name, { body: source, contentType });
    await info.attach(sample + '-edited.docx', { body: edited, contentType });
    await info.attach(sample + '-reopened.pdf', { body: await pdf.body(), contentType: 'application/pdf' });
    if (sample === 'anchors') {
      // Replace the eighth page break with an even-page section. Its page
      // number restarts at 1, but the binding follows the physical sheet.
      const url = '/api/v1/documents/' + reopened;
      const {content, version} = (await (await request.get(url, {headers})).json()).data;
      const breaks = content.body.flatMap((b: {type:string}, i:number) => b.type === 'PageBreak' ? [i] : []);
      expect(breaks).toHaveLength(15);
      const start_block = breaks[7];
      content.body.splice(start_block, 1);
      content.professional.sections = [{start_block, page_settings:content.page_settings,
        layout:{...content.professional.first_section, break_kind:'evenPage', page_number_start:1}}];
      const changed = await request.put(url, {headers, data:{content,expected_version:version}});
      expect(changed.status()).toBe(200);
      await page.reload();
      const sheets = page.locator('.writer-physical-page');
      await expect(sheets).toHaveCount(17);
      await expect(sheets.nth(8)).toHaveAttribute('data-parity-blank','');
      const expected = [[436,304],[72,48],[72,48],[436,304],
        [544,432],[24,8],[24,8],[544,432]];
      await expect.poll(() => editor.locator('[data-writer-picture]').evaluateAll(frames => {
        const sheets = document.querySelectorAll('.writer-physical-page');
        return frames.slice(9).map((f,i) => {
          const sheet = sheets[9+i].getBoundingClientRect();
          const box = f.getBoundingClientRect();
          return [Math.round(box.left-sheet.left), Math.round(box.top-sheet.top)];
        });
      })).toEqual(expected);
      const html = await request.post(url+'/export/html', {headers});
      expect(html.status()).toBe(200);
      const preview = await page.context().newPage();
      try {
        await preview.setContent(await html.text());
        const actual = await preview.locator('[data-page-anchor]').evaluateAll(frames =>
          frames.slice(-8).map(f => {
            const sheet = f.closest('.writer-sheet')!.getBoundingClientRect();
            const box = f.getBoundingClientRect();
            return [Math.round(box.left-sheet.left)+72, Math.round(box.top-sheet.top)+48];
          }));
        expect(actual).toEqual(expected);
      } finally {
        await preview.close();
      }
      const shifted = await request.post(url+'/export/pdf', {headers, timeout:60_000});
      expect(shifted.status()).toBe(200);
      await info.attach('anchors-parity.pdf', {body:await shifted.body(),contentType:'application/pdf'});
    }
    if (sample === 'citations') {
      // Isolate the picture placement and numbering variants. Reimport each download separately.
      const url = '/api/v1/documents/' + reopened;
      const current = await request.get(url, { headers });
      expect(current.status()).toBe(200);
      const initial = (await current.json()).data;
      let version = initial.version;
      type SpellingCase = [string, string, number, string, number, [string, string, string]];
      const spelling: Record<string, SpellingCase> = JSON.parse(
        await readFile(join(__dirname, '../../tests/office/citation-spelling.json'), 'utf8'));
      for (const [variant, footnote, endnote, labels, languages] of [
        ['offset', { format: 'upperRoman' }, { format: 'upperLetter' }, ['IV', 'B', 'V']],
        ['floating', { format: 'upperRoman' }, { format: 'upperLetter' }, ['IV', 'B', 'V']],
        ['symbols', { format: 'chicago' }, { format: 'decimalEnclosedCircle' }, ['§', '②', '**']],
        ['custom', { format: 'custom', pattern: '<001>' }, { format: 'custom', pattern: '[A]', start: 28 },
          ['<004>', '[AB]', '<005>']],
        ...Object.entries(spelling).map(([name, [lang, override, start, format, end, labels]]) =>
          [name, {format:'ordinalText', start}, {format, start:end}, labels, [lang, override]] as const),
      ] as const) {
        const content = structuredClone(initial.content);
        const offsets = variant === 'offset' ? [[-48,-40], [192,-16]]
          : variant === 'floating' ? [[144,48], [192,24]] : null;
        if (offsets) {
          const notes = [content.body[1].runs[1].note,
            content.body[2].rows[0].cells[0].blocks[0].runs[1].note];
          for (const [i, note] of notes.entries()) {
            note.blocks[0].runs.at(-1).picture.anchor = {
              horizontal: { origin: 'column', position: { offset: offsets[i][0] * 9525 } },
              vertical: { origin: 'paragraph', position: { offset: offsets[i][1] * 9525 } },
              simple: null, wrap: 'wrapNone', wrap_side: 'bothSides', behind: false, layer: 42,
              distances: [9525, 19050, 28575, 38100], allow_overlap: true, layout_in_cell: true,
            };
          }
        }
        const rules = content.professional.first_section.note_numbering;
        rules.footnote = { start: 4, restart: 'eachSect', ...footnote };
        rules.endnote = { start: 2, restart: 'continuous', ...endnote };
        if (languages) {
          content.professional.language = languages[0];
          content.body[1].runs[1].note.language = languages[1];
        }
        const changed = await request.put(url, { headers, data: { content, expected_version: version } });
        expect(changed.ok()).toBeTruthy();
        version = (await changed.json()).data.version;
        const download = await request.post(url + '/export/docx', { headers });
        expect(download.status()).toBe(200);
        const docx = await download.body();
        await info.attach('citations-' + variant + '.docx', { body: docx, contentType });
        const copy = await upload(docx);
        await page.goto('/writer/' + copy);
        await expect(edit).toHaveText('EditHere!', { timeout: 30_000 });
        const notes = editor.locator('[data-writer-note]');
        await expect(notes).toHaveCount(3);
        expect(await notes.evaluateAll(nodes => nodes.map(n => n.getAttribute('data-writer-label')))).toEqual(labels);
        if (offsets) {
          for (const [i, expected] of offsets.entries()) {
            const marker = notes.nth(i);
            await marker.focus();
            for (const selector of ['.writer-note-preview', '.writer-note-content']) {
              if (selector === '.writer-note-content') await marker.press('Enter');
              const panel = page.locator(selector);
              await expect(panel.locator('img')).toHaveAttribute('alt', i ? 'End badge' : 'Foot badge');
              await expect.poll(() => panel.evaluate(root => {
                const frame = root.querySelector('[data-writer-picture]')!;
                const p = frame.closest('p')!.getBoundingClientRect();
                const box = frame.getBoundingClientRect(), outer = root.getBoundingClientRect();
                return [Math.round(box.left-p.left), Math.round(box.top-p.top), box.width, box.height,
                  box.left >= outer.left && box.top >= outer.top && box.right <= outer.right && box.bottom <= outer.bottom];
              })).toEqual([...expected, 40, 32, true]);
            }
            await page.keyboard.press('Escape');
            await expect(page.locator('.writer-note-editor')).toHaveCount(0);
          }
        }
        if (languages) {
          expect(await notes.evaluateAll(nodes => nodes.map(n => n.getAttribute('lang')))).toEqual([languages[1], null, null]);
        }
        const print = await request.post('/api/v1/documents/' + copy + '/export/pdf', { headers, timeout: 60_000 });
        expect(print.status()).toBe(200);
        const printed = await print.body();
        await info.attach('citations-' + variant + '.pdf', { body: printed, contentType: 'application/pdf' });
      }
      // Replay the same attached downloads as the offline verifier in a single process.
      const downloads = info.attachments.filter(file =>
        file.name === name || file.name.startsWith('citations-'));
      const encoded = Object.fromEntries(downloads.map(file => [file.name, file.body!.toString('base64')]));
      expect(Object.keys(encoded)).toHaveLength(downloads.length);
      execFileSync(python, ['-B', join(__dirname, '../../crates/export/tests/writer_citations.py'), '--downloads'],
        { input: JSON.stringify(encoded) });
    }
    if (sample === 'columns') {
      // Split a formatted paragraph in the first section, then insert before
      // the first paragraph of the next section using the other command.
      const url = '/api/v1/documents/' + reopened;
      const read = async () => (await (await request.get(url, { headers })).json()).data.content;
      const starts = (doc: any) => doc.professional.sections.map((s: any) => s.start_block);
      const original = await read();
      const [second, third] = starts(original);
      await insertPageBreak(page, editor, url, 'West', 2, false);
      const split = await read();
      expect(starts(split)).toEqual([second+2,third+2]);
      expect(split.body[0].runs.map((run:any) => run.text).join('')).toBe('We');
      expect(split.body[1].type).toBe('PageBreak');
      expect(split.body[2].runs.map((run:any) => run.text).join('')).toBe('st!');
      expect(split.body.slice(3)).toEqual(original.body.slice(1));
      await insertPageBreak(page, editor, url, 'Alpha', 0, true);
      const result = await read();
      expect(starts(result)).toEqual([second+2,third+3]);
      expect(result.body[second+2].type).toBe('PageBreak');
      expect(result.body.slice(second+3)).toEqual(original.body.slice(second));
      await page.reload();
      await expect(editor.locator('.writer-page-break')).toHaveCount(2, {timeout:30_000});
      await expect(editor.locator('[data-writer-columns]')).not.toHaveCount(0);
    }
    await info.attach('browser-' + sample + '.json', { contentType: 'application/json',
      body: JSON.stringify({ result: 'passed', browser: browserName, browser_version: browser.version() }) });
  });

for (const [sample, offset] of [['fractional', 56], ['negative', -13]] as const) {
  test('Writer inline note pictures keep their column position ('+sample+') @ui', async ({page, request}, info) => {
    const auth = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Writer@12345');
    const headers = authHeaders(auth.token);
    await signIn(page, auth);
    const tool = join(__dirname, '../../tests/office/probe_note_indent.py');
    const name = 'note-indent-' + sample;
    const source = execFileSync(python, ['-B', tool, '--fixture', sample]);
    const dialog = page.locator('dialog.writer-note-editor');
    const open = async (data:Buffer, expected:string) => {
      const id = await uploadDocx(request, headers, name+'.docx', data);
      await page.goto('/writer/' + id);
      const marker = page.locator('.writer-body [data-writer-note]');
      await marker.focus();
      for (const selector of ['.writer-note-preview', '.writer-note-content']) {
        if (selector === '.writer-note-content') await marker.press('Enter');
        const panel = page.locator(selector);
        await expect(panel.locator('p')).toHaveText(['Line00',expected,'Line02','Line03']);
        await expect.poll(() => panel.evaluate(root => {
          const parts = root.querySelectorAll('p');
          const start = parts[2].getBoundingClientRect().left;
          const text = parts[1].querySelector('[data-writer-run]')!.getBoundingClientRect();
          if (text.left < root.getBoundingClientRect().left) return [];
          const frame = root.querySelector('[data-writer-picture]')!.getBoundingClientRect();
          return [text.left-start, frame.left-start, frame.top-parts[1].getBoundingClientRect().top,
                  frame.width, frame.height].map(Math.round);
        })).toEqual([offset,192,8,40,32]);
      }
      return id;
    };
    const id = await open(source,'Line01');
    await dialog.getByText('Line01',{exact:true}).fill('Line01!');
    const saved = page.waitForResponse(r => r.request().method()==='PUT' &&
      new URL(r.url()).pathname==='/api/v1/documents/'+id);
    await dialog.getByRole('button',{name:'Apply'}).click();
    expect((await saved).ok()).toBeTruthy();
    await open(await exportSectionDocx(page, info, name+'-edited.docx'), 'Line01!');
    await page.keyboard.press('Escape');
  });
}

for (const sample of ['note-tables', 'note-fields']) {
  test('Writer inline ' + sample.replace('-', ' ') + ' survive editing and DOCX reimport @ui', async ({page, request, browser, browserName}, info) => {
    test.setTimeout(120_000);
    const auth = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Writer@12345');
    const headers = authHeaders(auth.token);
    await signIn(page, auth);
    const editor = page.getByRole('textbox', {name:'Document body', exact:true});
    const markers = editor.locator('[data-writer-note]');
    const dialog = page.locator('dialog.writer-note-editor');
    const apply = dialog.getByRole('button', {name:'Apply'});
    const cell = (text:string) => dialog.getByText(text, {exact:true});
    if (sample === 'note-tables') {
      const edit = editor.locator('[data-writer-run]').filter({hasText:/^EditHere/});
      const tool = join(__dirname, '../../tests/office/note_tables.py');
      const bytes = execFileSync(python, ['-B', tool]);
      const checkBorders = async (root: Locator) => {
        const header = root.locator('td[colspan="2"]');
        await expect(header).toHaveCSS('border-top-style', 'double');
        // Check the exact document units before each engine snaps to device pixels.
        const top = await header.evaluate(el => [(el as HTMLElement).style.borderTopWidth, getComputedStyle(el).borderTopWidth]);
        expect(top[0]).toBe('4.5pt');
        expect(Math.abs(parseFloat(top[1]) - 6)).toBeLessThan(.2);
        await expect(header).toHaveCSS('border-top-color', 'rgb(35, 112, 150)');
        await expect(header).toHaveCSS('border-left-style', 'none');
        await expect(header).toHaveCSS('border-right-style', 'none');
        await expect(header).toHaveCSS('border-bottom-style', 'dotted');
        await expect(root.locator('td[rowspan="2"]')).toHaveCSS('border-bottom-style', 'solid');
        const inner = root.locator('table table td');
        await expect(inner).toHaveCSS('border-top-style', 'none');
        await expect(inner).toHaveCSS('border-right-style', 'dashed');
        const right = await inner.evaluate(el => [(el as HTMLElement).style.borderRightWidth, getComputedStyle(el).borderRightWidth]);
        expect(right[0]).toBe('0.875pt');
        expect(Math.abs(parseFloat(right[1]) - 7/6)).toBeLessThan(.25);
        await expect(inner).toHaveCSS('border-right-color', 'rgb(138, 81, 44)');
      };
      const openTables = async (data: Buffer, saved: boolean, direct = false) => {
        const key = await uploadDocx(request, headers, 'note-tables.docx', data);
        await page.goto('/writer/' + key);
        await expect(edit).toHaveText(saved ? 'EditHere!' : 'EditHere', {timeout:30_000});
        const popup = page.locator('.writer-note-preview');
        for (const [i, prefix] of ['Foot', 'End'].entries()) {
          const marker = editor.locator('[data-writer-note]').nth(i);
          await marker.focus();
          await expect(popup.locator('table')).toHaveCount(2);
          await checkBorders(popup);
          await expect(popup.locator('[colspan="2"]')).toHaveText(prefix + (direct ? 'Title' : 'Header'));
          await expect(popup.locator('[rowspan="2"]')).toHaveText(prefix + (direct ? 'West' : 'Left'));
          await expect(popup.locator('table table a')).toHaveAttribute('href', 'https://example.org/' + prefix.toLowerCase() + 'note');
          await expect(popup.locator('table table img')).toHaveAttribute('alt', prefix + ' badge');
          await expect(popup.locator('table table a')).toHaveText((i ? 'Last' : '') + (direct ? 'Link' : 'Note'));
          await expect(popup).toContainText(prefix + (direct ? 'Final' : 'After'));
          await expect(marker).toHaveAccessibleName(new RegExp(prefix + (direct ? 'Title' : 'Header') + '.*' + prefix + 'Bottom'));
          await marker.press('Escape');
          await expect(popup).toHaveCount(0);
        }
        return '/api/v1/documents/' + key;
      };
      const address = await openTables(bytes, false);
      const changed = page.waitForResponse(r => r.request().method() === 'PUT'
        && new URL(r.url()).pathname === address && r.request().postData()?.includes('EditHere!') === true);
      await editEnd(page, edit, '!');
      expect((await changed).ok()).toBeTruthy();
      const tables = await exportDocx(page, info, 'note-tables-edited.docx');
      await info.attach('note-tables-edited.docx', {body:tables, contentType});
      const again = await openTables(tables, true);
      const output = await request.post(again + '/export/pdf', {headers, timeout:60_000});
      expect(output.status()).toBe(200);
      await info.attach('note-tables-reopened.pdf', {body:await output.body(), contentType:'application/pdf'});
      // Both note parts have an ID of 1. The endnote reference is also inside
      // a body table. A draft must address exactly one part and remain atomic.
      const track = page.getByRole('button', {name:'Track changes', exact:true});
      await track.click();
      await expect(editor).toHaveAccessibleDescription('Track changes');
      await markers.first().press('Enter');
      await expect(apply).toBeEnabled();
      await expect(dialog.getByRole('button', {name:'Merge cells'})).toHaveCount(0);
      await dialog.locator('table table a').fill('Cancelled');
      await expect(dialog.getByRole('status')).toContainText('Track Changes');
      await page.keyboard.press('Escape');
      await expect(dialog).toHaveCount(0);
      await track.click();
      await expect(editor).toHaveAccessibleDescription('');
      await markers.first().click();
      await dialog.locator('table table a').fill('Discarded');
      await dialog.getByRole('button', {name:'Cancel'}).click();
      await expect(dialog).toHaveCount(0);
      await expect(markers.first()).toHaveAccessibleName(/FirstNote/);
      for (const [i, prefix] of ['Foot','End'].entries()) {
        const marker = markers.nth(i);
        await marker.press('Enter');
        await expect(dialog.locator('table table a')).toHaveText(i ? 'LastNote' : 'Note');
        await checkBorders(dialog);
        await dialog.locator('[colspan="2"] [role=textbox]').fill(prefix + 'Title');
        await dialog.locator('[rowspan="2"] [role=textbox]').fill(prefix + 'West');
        await dialog.locator('table table a').fill(i ? 'LastLink' : 'Link');
        await dialog.getByText(prefix + 'After', {exact:true}).fill(prefix + 'Final');
        await apply.click();
        await expect(dialog).toHaveCount(0);
        await expect(marker).toHaveAccessibleName(new RegExp(prefix+'Title.*'+prefix+'West.*Link.*'+prefix+'Final'));
        if (!i) {
          await expect(markers.nth(1)).toHaveAccessibleName(/EndHeader.*LastNote/);
          await page.getByRole('button', {name:'Undo',exact:true}).click();
          await expect(marker).toHaveAccessibleName(/FootHeader.*FootLeft.*FirstNote.*FootAfter/);
          await page.getByRole('button', {name:'Redo',exact:true}).click();
          await expect(marker).toHaveAccessibleName(/FootTitle.*FootWest.*FirstLink.*FootFinal/);
        }
      }
      await markers.last().press('Space');
      const plainNote = dialog.getByRole('textbox');
      await plainNote.fill('Second');
      await plainNote.press('End');
      await page.keyboard.insertText('Memo');
      await expect(plainNote).toHaveText('SecondMemo');
      const saved = page.waitForResponse(r => r.request().method() === 'PUT'
        && new URL(r.url()).pathname === again && r.request().postData()?.includes('SecondMemo') === true);
      await apply.click();
      await expect(markers.last()).toHaveAccessibleName('SecondMemo');
      expect((await saved).ok()).toBeTruthy();
      await page.reload();
      await expect(markers.last()).toHaveAccessibleName('SecondMemo', {timeout:30_000});
      await expect(markers.first()).toHaveAccessibleName(/FootTitle.*FirstLink/);
      await expect(markers.nth(1)).toHaveAccessibleName(/EndTitle.*LastLink/);
      const direct = await exportDocx(page, info, 'note-tables-direct.docx');
      await info.attach('note-tables-direct.docx', {body:direct, contentType});
      const opened = await openTables(direct, true, true);
      await expect(markers.last()).toHaveAccessibleName('SecondMemo');
      const printed = await request.post(opened + '/export/pdf', {headers, timeout:60_000});
      expect(printed.status()).toBe(200);
      await info.attach('note-tables-direct.pdf', {body:await printed.body(), contentType:'application/pdf'});
      const toolButton = (name:string) => dialog.getByRole('button', {name, exact:true});
      const outerRows = dialog.locator('.writer-note-content > table > tbody > tr');
      const dataCell = (row:number, col:number) => outerRows.nth(row).locator(':scope > td').nth(col);
      await markers.first().press('Enter');
      await cell('FootTop').click();
      await toolButton('Delete row').click();
      await expect(outerRows).toHaveCount(2);
      await expect(dataCell(1,0)).toHaveText('FootWest');
      await expect(dialog.locator('img')).toHaveCount(0);
      await toolButton('Cancel').click();
      await expect(dialog).toHaveCount(0);
      await markers.first().press('Enter');
      await expect(dialog.locator('table table img')).toHaveCount(1);
      await cell('FootTop').click();
      await toolButton('Insert row below').click();
      await expect(dataCell(1,0)).toHaveAttribute('rowspan','3');
      await cell('FootTop').click();
      await toolButton('Insert column left').click();
      await expect(dataCell(0,0)).toHaveAttribute('colspan','3');
      await cell('FootTitle').click();
      await toolButton('Split cell').click();
      await expect(outerRows.first().locator('td')).toHaveCount(3);
      await dataCell(0,1).getByRole('textbox').fill('Center');
      await dataCell(0,2).getByRole('textbox').fill('East');
      await dataCell(1,1).getByRole('textbox').fill('Bridge');
      await dataCell(2,0).getByRole('textbox').fill('Lower');
      await dataCell(2,1).getByRole('textbox').fill('Band');
      await cell('Bridge').click();
      await toolButton('Merge cells').click();
      await cell('Lower').click();
      await expect(dataCell(1,1)).toHaveAttribute('rowspan','2');
      await expect(dataCell(1,1).locator('p')).toHaveText(['Bridge','Lower']);
      await cell('FootTitle').click();
      await toolButton('Merge cells').click();
      await cell('Lower').click();
      await expect(dialog.getByRole('status')).toContainText('Cannot edit');
      await expect(dataCell(1,0)).toHaveAttribute('rowspan','3');
      await dialog.locator('table table a').click();
      await expect(toolButton('Delete column')).toBeDisabled();
      await toolButton('Insert row below').click();
      await dialog.locator('table table tr').last().getByRole('textbox').fill('NestedRow');
      await apply.click();
      await expect(dialog).toHaveCount(0);
      await expect(markers.first()).toHaveAccessibleName(/Center.*Bridge.*Lower.*FirstLink.*NestedRow.*Band/);
      await page.getByRole('button', {name:'Undo',exact:true}).click();
      await expect(markers.first()).not.toHaveAccessibleName(/Bridge/);
      await page.getByRole('button', {name:'Redo',exact:true}).click();
      await expect(markers.first()).toHaveAccessibleName(/Bridge.*NestedRow/);
      await markers.nth(1).press('Enter');
      await cell('EndBottom').click();
      await toolButton('Delete row').click();
      await cell('EndWest').click();
      await toolButton('Delete column').click();
      await expect(outerRows).toHaveCount(2);
      await expect(dataCell(0,0)).toHaveText('EndTitle');
      await expect(dialog.locator('table table a')).toHaveText('LastLink');
      const committed = page.waitForResponse(r => {
        if (r.request().method() !== 'PUT' || new URL(r.url()).pathname !== opened) return false;
        const payload = r.request().postData() || '';
        return payload.includes('NestedRow') && !payload.includes('EndWest');
      });
      await apply.click();
      expect((await committed).ok()).toBeTruthy();
      const structured = await exportDocx(page, info, 'note-tables-grid.docx');
      await info.attach('note-tables-grid.docx', {body:structured, contentType});
      const gridId = await uploadDocx(request, headers, 'note-tables.docx', structured);
      await page.goto('/writer/' + gridId);
      await expect(edit).toHaveText('EditHere!', {timeout:30_000});
      await markers.first().press('Enter');
      await expect(dataCell(1,0)).toHaveAttribute('rowspan','3');
      await expect(dataCell(1,1).locator('p')).toHaveText(['Bridge','Lower']);
      await expect(dialog.locator('table table tr').last()).toHaveText('NestedRow');
      await expect(dialog.locator('table table img')).toHaveAttribute('alt','Foot badge');
      await page.keyboard.press('Escape');
      await expect(dialog).toHaveCount(0);
      await markers.nth(1).press('Enter');
      await expect(outerRows).toHaveCount(2);
      await expect(toolButton('Delete column')).toBeDisabled();
      await expect(dialog.locator('table table img')).toHaveAttribute('alt','End badge');
      await page.keyboard.press('Escape');
      const gridPrint = await request.post('/api/v1/documents/' + gridId + '/export/pdf', {headers, timeout:60_000});
      expect(gridPrint.status()).toBe(200);
      await info.attach('note-tables-grid.pdf', {body:await gridPrint.body(), contentType:'application/pdf'});

      // Footnote 1 and endnote 1 contain the same link text at the same
      // nesting depth. The other footnote starts with a plain paragraph.
      const button = (name:string) => page.getByRole('button', {name, exact:true});
      const savedMarks = async (key:string, count:number) => {
        await expect.poll(async () => {
          const response = await request.get('/api/v1/documents/' + key, {headers});
          return (await response.json()).data.content.professional.revisions?.length ?? 0;
        }).toBe(count);
      };
      const capture = async (key:string, stage:string) => {
        const stem = 'note-tables-' + stage;
        const raw = await exportDocx(page, info, stem+'.docx');
        await info.attach(stem+'.docx', {body:raw, contentType});
        const print = await request.post('/api/v1/documents/' + key + '/export/pdf', {headers, timeout:60_000});
        expect(print.status()).toBe(200);
        await info.attach(stem+'.pdf', {body:await print.body(), contentType:'application/pdf'});
        return raw;
      };
      await track.click();
      await expect(editor).toHaveAccessibleDescription('Track changes');
      for (const i of [0,1,2]) {
        await markers.nth(i).press('Enter');
        await expect(dialog.getByRole('status')).toContainText('Track Changes');
        if (i === 0) await cell('FootTitle').fill('FootTopic');
        if (i === 2) await dialog.getByRole('textbox').fill('SecondIdea');
        else await dialog.locator('table table a').fill(i ? 'LastPage' : 'Page');
        await apply.click();
        await expect(dialog).toHaveCount(0);
      }
      await savedMarks(gridId, 8);
      const pending = await capture(gridId, 'pending');
      const reviewId = await uploadDocx(request, headers, 'note-tables.docx', pending);
      await page.goto('/writer/' + reviewId);
      await expect(markers.first()).toHaveAccessibleName(/FootTopic.*FirstPage.*NestedRow/, {timeout:30_000});
      await expect(markers.nth(1)).toHaveAccessibleName(/LastPage/);
      await button('Changes').click();
      const rows = page.locator('.writer-revision');
      await expect(rows).toHaveCount(8);
      await rows.filter({hasText:/Delete · .*#2 · Memo/}).getByRole('button',{name:'Reject',exact:true}).click();
      await expect(rows).toHaveCount(7);
      await expect(markers.last()).toHaveAccessibleName('SecondMemoIdea');
      await button('Undo').click();
      await expect(rows).toHaveCount(8);
      for (const accept of [false,true]) {
        await button((accept ? 'Accept' : 'Reject')+' all tracked changes').click();
        await expect(rows).toHaveCount(0);
        await expect(markers.first()).toHaveAccessibleName(accept ? /FootTopic.*FirstPage/ : /FootTitle.*FirstLink/);
        await expect(markers.nth(1)).toHaveAccessibleName(accept ? /LastPage/ : /LastLink/);
        await expect(markers.last()).toHaveAccessibleName(accept ? 'SecondIdea' : 'SecondMemo');
        await savedMarks(reviewId,0);
        await capture(reviewId, accept ? 'accepted' : 'rejected');
        if (!accept) {
          await button('Undo').click();
          await expect(rows).toHaveCount(8);
          await savedMarks(reviewId,8);
        }
      }
    } else {
      const fieldBytes = execFileSync(python, ['-B', join(__dirname, '../../tests/office/note_fields.py')]);
      const openFields = async (raw:Buffer, edited:boolean) => {
        const key = await uploadDocx(request, headers, 'note-fields.docx', raw);
        // Open the first view between mounting the note and measuring fields.
        // Keep the same view open when the first layout frame completes.
        await page.addInitScript(({key, edited}) => {
          if (location.pathname !== '/writer/' + key) return;
          const observer = new MutationObserver(() => {
            const marker = document.querySelector<HTMLElement>('.writer-body [data-writer-note]');
            if (!marker) return;
            observer.disconnect();
            if (edited) marker.focus();
            else marker.click();
          });
          observer.observe(document, {childList:true, subtree:true});
        }, {key, edited});
        await page.goto('/writer/' + key);
        await expect(editor.locator('[data-writer-field]')).toHaveText(['40','9','41','11'], {timeout:30_000});
        await expect(editor).not.toContainText('STALE');
        const rate = edited ? '127' : '17';
        const expected = [['9','3',rate,'1','First',edited ? '72' : '39'],['11','3',rate,'1'],['10','3','2']];
        const initial = edited ? page.locator('.writer-note-preview') : dialog;
        await expect(initial.locator('[data-writer-field]')).toHaveText(expected[0], {timeout:60_000});
        await page.keyboard.press('Escape');
        await expect(initial).toHaveCount(0);
        if (edited) await markers.first().blur();
        for (const [i,labels] of expected.entries()) {
          const marker = markers.nth(i);
          await marker.focus();
          const preview = page.locator('.writer-note-preview');
          await expect(preview.locator('[data-writer-field]')).toHaveText(labels);
          await expect(preview).not.toContainText('STALE');
          await marker.press('Enter');
          await expect(dialog.locator('[data-writer-field]')).toHaveText(labels);
          await expect(dialog.locator('[data-writer-field][contenteditable="true"]')).toHaveCount(0);
          await page.keyboard.press('Escape');
          await expect(dialog).toHaveCount(0);
        }
        return key;
      };
      const fieldsId = await openFields(fieldBytes, false);
      const printFields = async (key:string, stage:string) => {
        const response = await request.post('/api/v1/documents/' + key + '/export/pdf', {headers, timeout:60_000});
        if (!response.ok()) throw Error(await response.text());
        await info.attach('note-fields-'+stage+'.pdf', {body:await response.body(), contentType:'application/pdf'});
      };
      await printFields(fieldsId, 'original');
      const rateRun = editor.getByText('17', {exact:true});
      await rateRun.click();
      await page.keyboard.press('Home');
      await page.keyboard.press('ArrowRight');
      await page.keyboard.insertText('2');
      await expect(editor.getByText('127',{exact:true})).toBeVisible();
      await markers.first().press('Enter');
      await expect(dialog.locator('[data-writer-field]').nth(2)).toHaveText('127');
      await cell('13').fill('24');
      const fieldSave = page.waitForResponse(r => r.request().method()==='PUT' &&
        new URL(r.url()).pathname==='/api/v1/documents/'+fieldsId &&
        r.request().postData()?.includes('"text":"24"') === true);
      await apply.click();
      expect((await fieldSave).ok()).toBeTruthy();
      await markers.first().focus();
      await expect(page.locator('.writer-note-preview td [data-writer-field]')).toHaveText('72');
      const fieldOutput = await exportDocx(page, info, 'note-fields-edited.docx');
      await info.attach('note-fields-edited.docx', {body:fieldOutput, contentType});
      const fieldsReopened = await openFields(fieldOutput, true);
      await printFields(fieldsReopened, 'reopened');
    }
    await info.attach('browser-' + sample + '.json', {contentType:'application/json',
      body:JSON.stringify({result:'passed', browser:browserName, browser_version:browser.version()})});
  });
}

test('Writer inline note drawings avoid collisions and wrap across paragraphs @ui', async ({page, request}, info) => {
  test.setTimeout(120_000);
  const auth = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Writer@12345');
  const headers = authHeaders(auth.token);
  const source = execFileSync(python, ['-B', join(__dirname, '../../tests/office/note_wrap.py')]);
  const id = await uploadDocx(request, headers, 'note-wrap.docx', source);
  const endpoint = '/api/v1/documents/' + id;
  await signIn(page, auth);
  await page.goto('/writer/' + id);
  await expect(page.locator('.connection-status')).toHaveText('Connected', {timeout:30_000});
  const dialog = page.locator('dialog.writer-note-editor');
  const recorded = [];
  async function inspect(panel:Locator, letter:string, side = 'bothSides') {
    await expect(panel.locator('[data-writer-picture]')).toHaveCount(2);
    const result = await panel.evaluate((root, prefix) => {
      const frames = [...root.querySelectorAll('[data-writer-picture]')].map(f => f.getBoundingClientRect());
      const origin = root.querySelector('p')!.getBoundingClientRect();
      const words = [];
      const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
      const range = document.createRange();
      for (let node; (node = walker.nextNode());) {
        for (const match of node.textContent!.matchAll(/[EF]\d\d/g)) {
          range.setStart(node, match.index!);
          range.setEnd(node, match.index! + 3);
          const box = range.getBoundingClientRect();
          const y = (box.top + box.bottom) / 2;
          const band = frames.findIndex(f => y >= f.top && y < f.bottom);
          if (!box.width || (band >= 0 && (band === 1 && prefix === 'E' ||
              box.right > frames[band].left - 3 && box.left < frames[band].right + 3)))
            throw Error('Drawing covers ' + match[0] + ' in ' + root.className + ' ' +
              JSON.stringify({band,box,frames,origin,pitch:getComputedStyle(root.querySelector('p')!).lineHeight}));
          words.push([match[0], band, box.left < frames[0].left]);
        }
      }
      return {frames:frames.map(f => [f.left-origin.left, f.top-origin.top, f.width, f.height].map(Math.round)),
        words:words.map(w => w[0]), sides:[0,1].map(b => [true,false].map(s => words.some(w => w[1]===b && w[2]===s)))};
    },letter);
    expect(result.frames).toEqual([[140,0,40,32],[140,32,40,32]]);
    expect(result.words).toEqual(Array.from({length:80},(_,i) => letter+String(i).padStart(2,'0')));
    const allowed = [side === 'bothSides' || side === 'left', side !== 'left'];
    expect(result.sides).toEqual([allowed, letter==='F' ? allowed : [false,false]]);
    recorded.push(result);
  }
  for (const [kind, letter] of [['footnote','F'],['endnote','E']]) {
    const marker = page.locator('.writer-body [data-writer-note='+kind+']').first();
    await marker.focus();
    await inspect(page.locator('.writer-note-preview'), letter);
    await marker.press('Enter');
    const panel = dialog.locator('.writer-note-content');
    await inspect(panel, letter);
    if (letter === 'F') {
      await panel.getByText('Intro',{exact:true}).fill('Entry');
      await inspect(panel, letter);
      const saved = page.waitForResponse(r => r.request().method()==='PUT' && new URL(r.url()).pathname===endpoint);
      await dialog.getByRole('button',{name:'Apply'}).click();
      expect((await saved).ok()).toBeTruthy();
    } else await page.keyboard.press('Escape');
    await expect(dialog).toHaveCount(0);
  }
  const saved = await exportSectionDocx(page, info, 'note-wrap-edited.docx');
  const copy = await uploadDocx(request, headers, 'note-wrap.docx', saved);
  await page.goto('/writer/'+copy);
  const marker = page.locator('.writer-body [data-writer-note=footnote]').first();
  await expect(marker).toHaveAccessibleName(/Entry/);
  await marker.focus();
  await inspect(page.locator('.writer-note-preview'), 'F');
  for (const [doc, name] of [[id,'note-wrap'],[copy,'note-wrap-reopened']]) {
    const pdf = await request.post('/api/v1/documents/'+doc+'/export/pdf',{headers, timeout:60_000});
    expect(pdf.status()).toBe(200);
    await info.attach(name+'.pdf',{body:await pdf.body(), contentType:'application/pdf'});
  }
  // A peer changes only the exclusion rule. Both drawings keep their
  // stored offsets, and the wider free band is on the right.
  for (const side of ['left','right','largest','none']) {
    const url = '/api/v1/documents/'+copy;
    const {content, version} = (await (await request.get(url,{headers})).json()).data;
    const note = content.body[1].runs[1].note;
    const runs = note.blocks.flatMap((p:{runs:object[]}) => p.runs);
    for (const {picture} of runs) if (picture) {
      if (side==='none') picture.anchor.wrap = 'wrapNone';
      else picture.anchor.wrap_side = side;
    }
    runs.find((r:{text:string}) => !r.text.includes('\ufffc')).text = side;
    expect((await request.put(url,{headers,data:{content,expected_version:version}})).ok()).toBeTruthy();
    await expect(marker).toHaveAccessibleName(new RegExp(side));
    await marker.blur();
    await marker.focus();
    const panel = page.locator('.writer-note-preview');
    if (side!=='none') await inspect(panel,'F',side);
    else {
      await expect(panel.locator('[data-writer-skip]')).toHaveCount(0);
      const delta = await panel.locator('[data-writer-picture]').evaluateAll(frames =>
        frames[1].getBoundingClientRect().top - frames[0].getBoundingClientRect().top);
      expect(delta).toBeCloseTo(32,1);
    }
  }
  await info.attach('note-wrap.json',{body:JSON.stringify(recorded),contentType:'application/json'});
});

test('Writer table sizing follows the containing cell after DOCX reimport @ui', async ({page,request},info) => {
  test.setTimeout(120_000);
  const auth = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Writer@12345');
  const headers = authHeaders(auth.token);
  await signIn(page,auth);
  const source = execFileSync(python, ['-B',join(__dirname,'../../tests/office/probe_table_sizing.py'),'--fixture','table-sizing']);
  for (const stage of ['original','reopened']) {
    const data = stage==='original' ? source : await exportSectionDocx(page,info,'table-sizing-edited.docx');
    const id = await uploadDocx(request, headers,'table-sizing.docx',data);
    const url = '/api/v1/documents/'+id;
    await page.goto('/writer/'+id);
    await expect(page.locator('.connection-status')).toHaveText('Connected',{timeout:30_000});
    const editor = page.getByRole('textbox',{name:'Document body',exact:true});
    const tables = editor.locator('table.writer-surface-table');
    await expect(tables).toHaveCount(7);
    const sizes = await tables.evaluateAll(nodes => nodes.map(node => ({
      width:parseFloat(getComputedStyle(node).width)*.75, layout:getComputedStyle(node).tableLayout,
      columns:[...node.querySelectorAll(':scope > colgroup > col')].map(col => parseFloat(getComputedStyle(col).width)*.75)
    })));
    expect(sizes.map(t=>Math.round(t.width))).toEqual([180,240,270,300,145,210,180]);
    await info.attach('table-sizing-'+stage+'.json',{body:JSON.stringify(sizes),contentType:'application/json'});
    const html = await request.post(url+'/export/html',{headers});
    expect(html.status()).toBe(200);
    const styles = await page.evaluate(s => {
      const doc = new DOMParser().parseFromString(s,'text/html');
      return [...doc.querySelectorAll('table')].map(t => [t.style.width,t.style.tableLayout]);
    },await html.text());
    expect(styles).toEqual([['240px','fixed'],['240pt','fixed'],['75%','fixed'],['300pt','fixed'],
                           ['50%','fixed'],['210pt','fixed'],['180pt','auto']]);
    const pdf = await request.post(url+'/export/pdf',{headers,timeout:60_000});
    expect(pdf.status()).toBe(200);
    await info.attach('table-sizing-'+stage+'.pdf',{body:await pdf.body(),contentType:'application/pdf'});
    const lead = editor.locator('[data-writer-run]').filter({hasText:/^Lead/});
    await expect(lead).toHaveText(stage==='original' ? 'Lead' : 'Lead!');
    if (stage==='original') {
      const save = page.waitForResponse(r => r.request().method()==='PUT' && new URL(r.url()).pathname===url
        && r.request().postData()?.includes('Lead!')===true);
      await editEnd(page,lead,'!');
      expect((await save).ok()).toBeTruthy();
    }
  }
});

for (const variant of ['continued','paired','paper','exclusion','restart']) {
  test('Writer inline note floating pictures in '+variant+' notes keep their page and line @ui', async ({page,request},info) => {
    test.setTimeout(150_000);
    const auth = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Writer@12345');
    const headers = authHeaders(auth.token);
    const name = 'note-'+variant;
    const sheets = [];
    const paper = variant!=='continued' && variant!=='paired';
    const source = execFileSync(python, ['-B',join(__dirname,'../../tests/office/note_wrap.py'),'--'+variant]);
    await signIn(page,auth);
    const dialog = page.locator('dialog.writer-note-editor');
    for (const stage of ['original','reopened']) {
      const data = stage==='original' ? source : await exportSectionDocx(page,info,name+'-edited.docx');
      const id = await uploadDocx(request,headers,name+'.docx',data);
      const endpoint = '/api/v1/documents/'+id;
      await page.goto('/writer/'+id);
      await expect(page.locator('.connection-status')).toHaveText('Connected',{timeout:30_000});
      const report = await request.post(endpoint+'/export/pdf',{headers,timeout:60_000});
      expect(report.status()).toBe(200);
      await info.attach(name+'-'+stage+'.pdf',{body:await report.body(),contentType:'application/pdf'});
      for (const kind of ['endnote','footnote']) {
        const foot = kind==='footnote';
        const marker = page.locator('.writer-body [data-writer-note='+kind+']').first();
        await marker.focus();
        for (const selector of ['.writer-note-preview','.writer-note-content']) {
          if (selector==='.writer-note-content') await marker.press('Enter');
          const panel = page.locator(selector);
          if (paper) {
            const sheet = panel.locator('[data-writer-note-sheet]');
            await expect(sheet).toHaveAttribute('data-writer-note-sheet',foot ? '2' : '4',{timeout:45_000});
            await expect(sheet.locator('img')).toHaveCount(2);
            const result = await sheet.evaluate(node => {
              const paper = node.getBoundingClientRect();
              const boxes = [...node.children].map(frame => {
                const bitmap = frame.querySelector('img')!;
                if (!bitmap.complete || !bitmap.naturalWidth) throw Error('Missing note bitmap');
                const r = frame.getBoundingClientRect();
                return [(r.left-paper.left)/paper.width, (r.top-paper.top)/paper.height,
                        r.width/paper.width,r.height/paper.height];
              });
              return {page:Number(node.getAttribute('data-writer-note-sheet')),aspect:paper.width/paper.height,boxes};
            });
            expect(result.boxes[1][1]).toBeGreaterThan(result.boxes[0][1]);
            sheets.push({stage,kind,selector,...result});
            continue;
          }
          const anchor = panel.locator('p').filter({has:page.locator('[data-writer-picture]')}).first();
          if (selector==='.writer-note-content') await anchor.scrollIntoViewIfNeeded();
          const boxes = await panel.evaluate(root => {
            const frames = [...root.querySelectorAll('[data-writer-picture]')];
            const origin = frames[0].closest('p')!.getBoundingClientRect();
            return frames.map(frame => {
              const r = frame.getBoundingClientRect();
              if (r.left < root.getBoundingClientRect().left) throw Error('Margin drawing clipped');
              return [r.left-origin.left,r.top-origin.top,r.width,r.height].map(Math.round);
            });
          });
          const x = variant==='continued' && foot ? -16 : 140;
          const y = variant==='continued' && !foot ? 40 : 0;
          expect(boxes).toEqual([[x,y,40,32],[x,y+32,40,32]]);
        }
        if (foot && stage==='original') {
          await dialog.getByText('Intro',{exact:true}).fill('Entry');
          const save = page.waitForResponse(r => r.request().method()==='PUT' && new URL(r.url()).pathname===endpoint);
          await dialog.getByRole('button',{name:'Apply'}).click();
          expect((await save).ok()).toBeTruthy();
        } else {
          if (foot) await expect(dialog.getByText('Entry',{exact:true})).toBeVisible();
          await page.keyboard.press('Escape');
        }
        await expect(dialog).toHaveCount(0);
      }
    }
    if (paper) {
      expect(sheets).toHaveLength(8);
      await info.attach(name+'.json',{body:JSON.stringify(sheets),contentType:'application/json'});
    }
  });
}

test('Writer inline note page numbers follow continued rows @ui', async ({page,request},info) => {
  test.setTimeout(240_000);
  const auth = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Writer@12345');
  const headers = authHeaders(auth.token);
  const data = execFileSync(python, ['-B','-c',
    'import sys;sys.path.insert(0,sys.argv[1]);import writer_pagination as w;sys.stdout.buffer.write(w.note_grid_source(tall=True))',
    join(__dirname,'../../crates/export/tests')]);
  const id = await uploadDocx(request, headers, 'note-grid-tall.docx', data);
  const endpoint = '/api/v1/documents/'+id;
  const read = async () => (await (await request.get(endpoint,{headers})).json()).data;
  const initial = await read();
  expect((await request.post(endpoint+'/note-preview',{headers})).status()).toBe(400);
  await signIn(page, auth);
  const requests:string[] = [];
  page.on('request', req => {
    const url = new URL(req.url());
    if (url.pathname === endpoint+'/note-preview') requests.push(url.searchParams.get('expected_version')!);
  });
  await page.goto('/writer/'+id);
  await expect(page.locator('.connection-status')).toHaveText('Connected',{timeout:30_000});
  const editor = page.getByRole('textbox',{name:'Document body',exact:true});
  const marker = editor.locator('[data-writer-note]').first();
  const popup = page.locator('.writer-note-preview');
  const dialog = page.locator('dialog.writer-note-editor');
  const observations = [];
  const check = async (stage:string, expected:string[]) => {
    await marker.focus();
    const results = popup.locator('[data-writer-field]');
    await expect(results).toHaveText(expected,{timeout:75_000});
    const preview = await results.allTextContents();
    await expect(marker).toHaveAttribute('aria-label',new RegExp('Data04 P '+expected[0]+'[\\s\\S]*Data15 P '+expected[1]+'[\\s\\S]*Data32 P '+expected[2]));
    await marker.press('Enter');
    const fields = dialog.locator('[data-writer-field]');
    await expect(fields).toHaveText(expected);
    observations.push({stage,preview,dialog:await fields.allTextContents()});
    await page.keyboard.press('Escape');
    await expect(dialog).toHaveCount(0);
    const printed = await request.post(endpoint+'/export/pdf',{headers,timeout:75_000});
    expect(printed.status()).toBe(200);
    await info.attach(stage+'.pdf',{body:await printed.body(),contentType:'application/pdf'});
  };
  await expect(editor).toContainText('Intro00');
  expect(requests).toEqual([]);
  await check('note-grid-tall',['1','2','3']);
  const peer = await read();
  expect(peer.version).toEqual(initial.version);
  peer.content.body.splice(0,6);
  expect((await request.put(endpoint,{headers,data:{content:peer.content,expected_version:peer.version}})).ok()).toBeTruthy();
  await expect(editor).not.toContainText('Intro00',{timeout:15_000});
  const stale = await request.post(endpoint+'/note-preview?expected_version='+initial.version,{headers});
  expect(stale.status()).toBe(409);
  const changed = await read();
  await check('note-grid-tall-edited',['1','1','2']);
  expect(requests).toEqual([String(initial.version),String(changed.version)]);
  expect((await read()).content).toEqual(changed.content);
  await info.attach('note-page-values.json',{body:JSON.stringify(observations),contentType:'application/json'});
});

test('Writer inline note ignores stale endnote pages @ui', async ({page,request},info) => {
  test.setTimeout(150_000);
  const auth = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Writer@12345');
  const headers = authHeaders(auth.token);
  const data = execFileSync(python, ['-B',join(__dirname,'../../tests/office/note_fields.py'),'--long-endnote']);
  const id = await uploadDocx(request,headers,'long-endnote.docx',data);
  const endpoint = '/api/v1/documents/'+id;
  const peer = (await (await request.get(endpoint,{headers})).json()).data;
  await signIn(page, auth);
  let unblock!: () => void;
  const hold = new Promise<void>(resolve => { unblock = resolve; });
  let received!: (values:string[]) => void;
  const old = new Promise<string[]>(resolve => { received = resolve; });
  const original = endpoint+'/note-preview?expected_version='+peer.version;
  await page.route(url => url.pathname+url.search === original, async route => {
    const response = await route.fetch({timeout:60_000});
    const results = (await response.json()).data;
    const rows = peer.content.body[0].runs[1].note.blocks;
    received([0,23,46].flatMap(i => results.fields[rows[i].id]));
    await hold;
    await route.fulfill({response});
  });
  await page.goto('/writer/'+id);
  await expect(page.locator('.connection-status')).toHaveText('Connected',{timeout:30_000});
  const marker = page.locator('.writer-body [data-writer-note=endnote]');
  const preview = page.locator('.writer-note-preview [data-writer-field]');
  await marker.focus();
  await expect(preview).toHaveText(Array(6).fill('?'));
  const prior = await old;
  expect(prior).toEqual(['9','2','10','2','10','2']);
  const print = async (stage:string) => {
    const report = await request.post(endpoint+'/export/pdf',{headers,timeout:60_000});
    expect(report.status()).toBe(200);
    await info.attach(stage+'.pdf',{body:await report.body(),contentType:'application/pdf'});
  };
  await print('long-endnote');
  await marker.press('Escape');
  peer.content.body[0].runs[1].note.blocks.splice(1,18);
  expect((await request.put(endpoint,{headers,data:{content:peer.content,expected_version:peer.version}})).ok()).toBeTruthy();
  await expect(marker).not.toHaveAccessibleName(/Line01/);
  await marker.blur();
  await marker.focus();
  const current = ['9','2','9','2','10','2'];
  await expect(preview).toHaveText(current,{timeout:60_000});
  const late = page.waitForResponse(r => r.url().endsWith(original));
  unblock();
  await (await late).finished();
  await marker.press('Enter');
  const fields = page.locator('dialog.writer-note-editor [data-writer-field]');
  await expect(fields).toHaveText(current);
  await page.keyboard.press('Escape');
  await expect(page.locator('dialog.writer-note-editor')).toHaveCount(0);
  await marker.blur();
  await marker.focus();
  await expect(preview).toHaveText(current);
  await print('long-endnote-edited');
  await info.attach('endnote-page-values.json',{body:JSON.stringify([prior,await preview.allTextContents()]),contentType:'application/json'});
});

test('Writer reviews an open note draft after a peer edit @ui', async ({page, request}) => {
  test.setTimeout(60_000);
  const auth = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Writer@12345');
  const headers = authHeaders(auth.token);
  const {body} = await createDocument(request, auth.token, 'Note baseline', 'writer');
  const endpoint = '/api/v1/documents/' + body.data.id;
  const read = async () => (await (await request.get(endpoint, {headers})).json()).data;
  const initial = await read();
  const paragraph = (runs: object[]) => ({id: randomUUID(), type:'Paragraph', runs,
    alignment:'Left', spacing:{before:0, after:8, line_height:1.15}});
  const note = {kind:'footnote', id:7, blocks:[paragraph([{text:'Original'}])]};
  initial.content.body = [paragraph([{text:'Body'}, {text:'\ufffc', note}])];
  expect((await request.put(endpoint, {headers, data:{
    content: initial.content, expected_version: initial.version,
  }})).ok()).toBe(true);
  await signIn(page, auth);
  await page.goto('/writer/' + body.data.id);
  await expect(page.locator('.connection-status')).toHaveText('Connected', {timeout:30_000});
  const marker = page.locator('.writer-body [data-writer-note]');
  await expect(marker).toHaveAccessibleName('Original');
  await marker.click();
  const dialog = page.locator('dialog.writer-note-editor');
  const draft = dialog.getByRole('textbox');
  const apply = dialog.getByRole('button', {name:'Apply'});
  await draft.fill('Uncommitted');
  const peer = await read();
  peer.content.body[0].runs[1].note.blocks[0].runs[0].text = 'Peer update';
  expect((await request.put(endpoint, {headers, data:{
    content:peer.content, expected_version:peer.version,
  }})).ok()).toBe(true);
  await expect(marker).toHaveAttribute('aria-label','Peer update');
  await apply.click();
  await expect(apply).toBeDisabled();
  await expect(dialog.getByRole('status')).toContainText('document has changed');
  await expect(draft).toHaveText('Uncommitted');
  await page.keyboard.press('Escape');
  await expect(dialog).toHaveCount(0);
  await marker.press('Enter');
  await expect(draft).toHaveText('Peer update');
  await draft.fill('Merged');
  const persisted = page.waitForResponse(r => new URL(r.url()).pathname === endpoint &&
    r.request().method() === 'PUT');
  await apply.click();
  expect((await persisted).ok()).toBe(true);
  await expect(marker).toHaveAccessibleName('Merged');
  await page.getByRole('button', {name:'Undo',exact:true}).click();
  await expect(marker).toHaveAccessibleName('Peer update');
  await expect.poll(async () => (await read()).content.body).toEqual(peer.content.body);
});

async function checkWriterRoundTrip(
  {page, request, browserName, browser}: {page: Page, request: APIRequestContext, browserName: string, browser: Browser},
  info: TestInfo, headers: ReturnType<typeof authHeaders>, editor: Locator, stem: string, selector: string,
  measure: (elements: Locator, edited: boolean) => Promise<unknown>, initial: unknown, changed: unknown,
) {
  const saved = stem+'-edited.docx';
  const data = await exportDocx(page,info,saved);
  await info.attach(saved,{body:data,contentType});
  const id = await uploadDocx(request,headers,saved,data);
  await page.goto('/writer/'+id);
  const reopened = await measure(editor.locator(selector),true);
  const endpoint = '/api/v1/documents/'+id;
  const version = (await (await request.get(endpoint,{headers})).json()).data.version;
  const stages:Record<string,unknown> = {initial, changed, reopened};
  for (const ext of ['html','pdf']) {
    const response = await request.post(endpoint+'/export/'+ext+'?expected_version='+version,{headers, timeout:60_000});
    expect(response.status(),response.ok() ? ext : await response.text()).toBe(200);
    const body = await response.body();
    await info.attach(stem+'.'+ext, {body, contentType:ext==='html'?'text/html':'application/pdf'});
    if (ext === 'html') {
      const html = await page.context().newPage();
      await html.setContent(body.toString('utf8'));
      stages.html = await measure(html.locator(selector),true);
      await html.close();
    }
  }
  await info.attach('browser-'+stem+'.json',{body:Buffer.from(JSON.stringify({stages,browser:browserName,browser_version:browser.version()})),contentType:'application/json'});
}

test('Writer aligns vertical tabs in sections and table cells @ui', async ({page, request, browserName, browser}, info) => {
  test.setTimeout(120_000);
  const auth = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Writer@12345');
  await signIn(page, auth);
  const headers = authHeaders(auth.token);
  const name = 'writer-vertical-tabs.docx';
  const id = await uploadDocx(request, headers, name, await readFile(join(__dirname, '../../crates/export/tests/fixtures', name)));
  const editor = page.getByRole('textbox', {name:'Document body', exact:true});
  const rows = editor.locator('p[data-writer-tabs]');
  async function positions(elements: Locator, edited: boolean) {
    await expect(elements).toHaveCount(5);
    const result = await elements.evaluateAll(async nodes => {
      await document.fonts.ready;
      await new Promise(resolve => requestAnimationFrame(resolve));
      return nodes.map(p => {
        const style = getComputedStyle(p), box = p.getBoundingClientRect();
        const mode = style.writingMode, up = mode === 'sideways-lr';
        const dy = (r:DOMRect) => ((up ? box.bottom-r.bottom : r.top-box.top)+parseFloat(style.marginInlineStart))*.75;
        const walker = document.createTreeWalker(p, NodeFilter.SHOW_TEXT);
        const range = document.createRange();
        const stops = [];
        let afterTab = false;
        for (let n; (n=walker.nextNode());) {
          const value = n.textContent!;
          for (let i=0; i<value.length; i++) {
            if (value[i]==='\t') { afterTab=true; continue; }
            if (value[i]==='.' || (afterTab && !/[0-9]/.test(value[i]))) {
              range.setStart(n,i); range.setEnd(n,i+1);
              stops.push(dy(range.getBoundingClientRect()));
            }
            afterTab=false;
          }
        }
        const sheet = p.closest<HTMLElement>('[data-writer-track]');
        const startInset = sheet && (sheet.getBoundingClientRect().right - box.right)*.75;
        return {text:p.textContent, mode, stops, startInset, width:sheet?.getBoundingClientRect().width,
          height:p.closest('tr')?.getBoundingClientRect().height};
      });
    });
    expect(result.map(r=>r.mode)).toEqual(['vertical-rl','vertical-rl','sideways-lr','vertical-lr','vertical-rl']);
    expect(result[0].width).toBeGreaterThan(600);
    expect(Math.abs(result[0].startInset!)).toBeLessThan(1);
    expect(result[0].text).toBe(edited ? 'A\tOneMore\t12.50' : 'A\tOne\t12.50');
    for (const [i, row] of result.entries()) {
      const expected = i<3 ? [96,216] : [216];
      expect(row.stops,JSON.stringify(result)).toHaveLength(expected.length);
      row.stops.forEach((pt,j)=>expect(Math.abs(pt-expected[j]),JSON.stringify(result)).toBeLessThan(.65));
      if (i) expect(Math.abs(row.height!*.75-360)).toBeLessThan(1);
    }
    return result;
  }
  await page.goto('/writer/'+id);
  const initial = await positions(rows,false);
  await rows.first().evaluate(p => {
    const walker = document.createTreeWalker(p, NodeFilter.SHOW_TEXT);
    for (let n; (n=walker.nextNode());) {
      if (n.textContent === 'One') {
        (p.closest('[contenteditable=true]') as HTMLElement).focus();
        document.getSelection()!.collapse(n,3);
        return;
      }
    }
    throw Error('Missing vertical tab field');
  });
  await page.keyboard.insertText('More');
  await expect(rows.first()).toContainText('OneMore');
  const changed = await positions(rows,true);
  await checkWriterRoundTrip({page, request, browserName, browser}, info, headers, editor,
    'vertical-tabs', 'p[data-writer-tabs]', positions, initial, changed);
});

test('Writer clips exact rows without losing editable overflow @ui', async ({page, request, browserName, browser}, info) => {
  test.setTimeout(120_000);
  const auth = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Writer@12345');
  await signIn(page, auth);
  const headers = authHeaders(auth.token);
  const name = 'writer-row-heights.docx';
  const id = await uploadDocx(request, headers, name, await readFile(join(__dirname, '../../crates/export/tests/fixtures', name)));
  const editor = page.getByRole('textbox', {name:'Document body', exact:true});
  const table = editor.locator('table');
  async function measure(target: Locator, edited: boolean) {
    await expect(target.locator('tr')).toHaveCount(4);
    const record = await target.evaluate(async element => {
      await document.fonts.ready;
      await new Promise(resolve=>requestAnimationFrame(resolve));
      const rows = Array.from((element as HTMLTableElement).rows);
      const heights = rows.map(r=>r.getBoundingClientRect().height*.75);
      const cells = Array.from(element.querySelectorAll('td')).map(cell=>{
        const b = cell.getBoundingClientRect();
        const fields = Array.from(cell.querySelectorAll('p')).map(p=>{
          const a = p.getBoundingClientRect();
          return {text:p.textContent, top:(a.top-b.top)*.75, bottom:(b.bottom-a.bottom)*.75,
            left:(a.left-b.left)*.75, right:(b.right-a.right)*.75};
        });
        return {fields, span:cell.rowSpan, height:b.height*.75,
          clip:getComputedStyle(cell.firstElementChild!).overflow};
      });
      return {heights,cells};
    });
    const {heights,cells} = record;
    expect(heights[0], JSON.stringify(heights)).toBeCloseTo(36,0);
    expect(heights[1]).toBeGreaterThan(77);
    expect(heights[2]).toBeCloseTo(36,0);
    expect(heights[3]).toBeCloseTo(36,0);
    expect(cells[0].fields.map(f=>f.text)).toEqual([edited?'KeepEdit':'Keep','Shown','Edge','Hidden','Buried']);
    expect(cells[0].fields[0].top).toBeGreaterThan(1.5);
    expect(cells[0].fields[3].bottom).toBeLessThan(-20);
    expect(Math.abs(cells[1].fields[0].top-cells[1].fields[0].bottom)).toBeLessThan(1);
    for (const [i, field] of cells[2].fields.entries()) {
      expect(Math.abs(field.right - (5.4 + 16*i))).toBeLessThan(1);
    }
    expect(cells[2].fields[5].left).toBeLessThan(-30);
    expect(cells[3].fields[4].bottom).toBeGreaterThan(-1);
    expect(cells[6].span).toBe(2);
    expect(cells[6].height).toBeCloseTo(72,0);
    expect(cells[6].fields[5].bottom).toBeLessThan(-20);
    for (const i of [0,2,6]) expect(cells[i].clip).toBe('clip');
    return record;
  }
  await page.goto('/writer/'+id);
  const initial = await measure(table,false);
  await table.locator('p').first().click();
  await page.keyboard.press('End');
  await page.keyboard.insertText('Edit');
  const changed = await measure(table,true);
  await checkWriterRoundTrip({page, request, browserName, browser}, info, headers, editor,
    'row-heights', 'table', measure, initial, changed);
});

test('Writer paginates vertical text across sections and edits a continuation @ui', async ({page, request, browserName, browser}, info) => {
  test.setTimeout(120_000);
  const auth = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Writer@12345');
  const headers = authHeaders(auth.token);
  await signIn(page, auth);
  const source = execFileSync(python, ['-B', join(__dirname, '../../tests/office/vertical_flow.py')]);
  const id = await uploadDocx(request, headers, 'vertical-flow.docx', source);
  const editor = page.getByRole('textbox', {name:'Document body', exact:true});
  const selector = '[data-writer-column-flow="vertical"] > [data-writer-track]';
  const sheets = editor.locator(selector);
  async function measure(elements: Locator, edited: boolean) {
    await expect(elements).toHaveCount(9);
    const result = await elements.evaluateAll(async nodes => {
      await document.fonts.ready;
      return nodes.map(node => {
        const rect = node.getBoundingClientRect();
        const fields = [];
        const walker = document.createTreeWalker(node, NodeFilter.SHOW_TEXT);
        for (let n; (n=walker.nextNode());) {
          for (const m of n.textContent!.matchAll(/[ABC]\d\dX?/g)) {
            const range = document.createRange();
            range.setStart(n,m.index!);
            range.setEnd(n,m.index!+m[0].length);
            const box = range.getBoundingClientRect();
            fields.push([m[0], (box.left-rect.left)*.75, (box.top-rect.top)*.75]);
          }
        }
        return {mode:getComputedStyle(node).writingMode, fields, width:rect.width*.75, height:rect.height*.75, top:rect.top*.75};
      });
    });
    for (const [i, sheet] of result.entries()) {
      const section = Math.floor(i/3), start = i%3 * 14;
      expect(sheet.mode).toBe(['vertical-rl','vertical-lr','sideways-lr'][section]);
      expect(sheet.fields.map(f=>f[0]),JSON.stringify(sheet)).toEqual(
        Array.from({length:Math.min(14,33-start)},(_,j) => {
          const label = 'ABC'[section]+String(start+j).padStart(2,'0');
          return label === 'A18' && edited ? label+'X' : label;
        }));
      if (i%3) expect(Math.abs(sheet.top-result[i-1].top-180*72/25.4)).toBeLessThan(1);
    }
    return result;
  }
  await page.goto('/writer/'+id);
  const initial = await measure(sheets,false);
  await sheets.nth(1).evaluate(sheet => {
    const walker = document.createTreeWalker(sheet, NodeFilter.SHOW_TEXT);
    for (let n; (n=walker.nextNode());) {
      const offset = n.textContent!.indexOf('A18');
      if (offset >= 0) {
        (sheet.closest('[contenteditable=true]') as HTMLElement).focus();
        document.getSelection()!.collapse(n,offset+3);
        return;
      }
    }
    throw Error('Missing second-page line');
  });
  await page.keyboard.insertText('X');
  await expect(sheets.nth(1)).toContainText('A18X');
  const changed = await measure(sheets,true);
  await checkWriterRoundTrip({page, request, browserName, browser}, info, headers, editor,
    'vertical-flow', selector, measure, initial, changed);
});

test('Writer rotates East Asian text within horizontal runs and cells @ui', async ({page,request,browserName,browser}, info) => {
  test.setTimeout(120_000);
  const auth = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Writer@12345');
  const headers = authHeaders(auth.token);
  await signIn(page, auth);
  const source = execFileSync(python, ['-B', join(__dirname, '../../tests/office/rotated_text.py')]);
  const id = await uploadDocx(request, headers, 'rotated-text.docx', source);
  const editor = page.getByRole('textbox', {name:'Document body', exact:true});
  const lines = editor.locator('p');
  async function measure(elements: Locator, edited: boolean) {
    await expect(elements).toHaveCount(7);
    const result = await elements.evaluateAll(async nodes => {
      await document.fonts.ready;
      await new Promise(resolve=>requestAnimationFrame(resolve));
      return nodes.map(p => {
        const glyphs = Array.from(p.querySelectorAll('[data-writer-glyph]')).map(glyph => {
          const rect = glyph.getBoundingClientRect();
          const m = new DOMMatrix(getComputedStyle(glyph).transform);
          return {text:glyph.textContent, matrix:[m.a,m.b,m.c,m.d], x:rect.x, y:rect.y, width:rect.width, height:rect.height};
        });
        return {text:p.textContent, mode:getComputedStyle(p).writingMode, glyphs};
      });
    });
    expect(result.map(p=>p.text)).toEqual([edited?'A文字X中B12':'A文中B12','C日あカD','E漢F','G文H','I人J','K字L','M字N']);
    expect(result.map(p=>p.glyphs.map(g=>g.text).join(''))).toEqual([edited?'文字中':'文中','日あカ','','文','','字','']);
    for (const line of result) {
      expect(line.mode).toBe('horizontal-tb');
      for (const [index,g] of line.glyphs.entries()) {
        expect(g.matrix).toEqual([0,-1,1,0]);
        expect(Math.min(g.width,g.height)).toBeGreaterThan(10);
        if (index) expect(g.x).toBeGreaterThan(line.glyphs[index-1].x+10);
      }
    }
    return result;
  }
  await page.goto('/writer/'+id);
  const initial = await measure(lines,false);
  const glyphs = lines.first().locator('[data-writer-glyph]');
  await glyphs.first().evaluate(glyph => {
    (glyph.closest('[contenteditable=true]') as HTMLElement).focus();
    document.getSelection()!.collapse(glyph.firstChild,1);
  });
  await page.keyboard.insertText('字');
  await expect(glyphs).toHaveCount(3);
  await page.keyboard.insertText('X');
  await expect(lines.first()).toHaveText('A文字X中B12');
  const changed = await measure(lines,true);
  await checkWriterRoundTrip({page,request,browserName,browser},info,headers,editor,
    'rotated-text','p',measure,initial,changed);
});
