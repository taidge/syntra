import { test, postOffice } from './office-inputs';
import { navigateCalc, startCalcClock } from './calc-navigation';
import { expect, APIRequestContext, Page } from '@playwright/test';
import { readFile, writeFile } from 'node:fs/promises';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { registerUser, uniqueEmail, uniqueUsername } from './helpers';

test.describe('Independent Office fidelity fixtures @ui', () => {
  test.setTimeout(120_000);
  test.beforeEach(startCalcClock);
  test.use({ viewport: { width: 1600, height: 1100 }, locale: 'en-US' });

  async function imported(page: Page, request: APIRequestContext, extension: string, fixture = 'render-audit') {
    const auth = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Fidelity@Test12345');
    const headers = { Authorization: `Bearer ${auth.token}` };
    const user = (await (await request.get('/api/v1/auth/me', { headers })).json()).data;
    await page.addInitScript(({ token, user }) => {
      localStorage.setItem('syntra.auth', JSON.stringify({ token, user }));
      localStorage.setItem('locale', 'en');
      localStorage.setItem('theme', 'light');
    }, { token: auth.token, user });
    const response = await postOffice(request, {
      headers, multipart: { file: { name: `${fixture}.${extension}`, mimeType: 'application/octet-stream',
        buffer: await readFile(resolve(__dirname, `../../crates/export/tests/fixtures/${fixture}.${extension}`)) } },
    });
    expect(response.status(), await response.text()).toBe(201);
    const file = (await response.json()).data;
    const document = (await (await request.get(`/api/v1/documents/${file.document_id}`, { headers })).json()).data;
    return { headers, file, document };
  }

  for (const action of ['Insert row', 'Delete row', 'Insert column', 'Delete column']) {
    test(`XLSX sparse structural edit preserves offscreen cells after ${action}`, async ({ page, request, browserName, browser }, testInfo) => {
      const { headers, file, document } = await imported(page, request, 'xlsx', 'sparse-structure');
      const url = `/api/v1/documents/${file.document_id}`;
      const current = async () => {
        const response = await request.get(url, { headers });
        expect(response.ok()).toBeTruthy();
        return (await response.json()).data;
      };
      const source = document.content.sheets[0];
      source.row_heights = { 59: 64 };
      source.column_widths = { 26: 180 };
      source.merged_cells = [{ start: { row: 59, col: 26 }, end: { row: 60, col: 27 } }];
      const sized = await request.put(url, {
        headers, data: { content: document.content, expected_version: document.version },
      });
      expect(sized.ok()).toBeTruthy();
      const startingVersion = (await sized.json()).data.version;
      await navigateCalc(page, { id:file.document_id });
      await expect(page.getByRole('button', { name: 'A1', exact: true })).toHaveText('Origin');
      await page.getByRole('button', { name: action, exact: true }).first().click();
      await expect.poll(async () => (await current()).version).toBeGreaterThan(startingVersion);
      await expect(page.locator('.save-status')).toHaveText('Saved');
      await navigateCalc(page, 'reload');
      const delta = action.startsWith('Insert') ? 1 : -1;
      const byRow = action.endsWith('row');
      const origin = delta < 0 ? 'A1' : byRow ? 'A2' : 'B1';
      await expect(page.getByRole('button', { name: origin, exact: true })).toHaveText(delta < 0 ? '' : 'Origin');
      await expect(page.locator('.save-status')).toHaveText('Saved');
      const sheets = (await current()).content.sheets;
      const cells = sheets[0].cells as [{ row: number, col: number }, { value: unknown, format: { bold: boolean } }][];
      const shiftedCell = (row: number, col: number) =>
        cells.find(([point]) => point.row === row + (byRow ? delta : 0) && point.col === col + (byRow ? 0 : delta))?.[1];
      expect(cells).toHaveLength(delta === 1 ? 4 : 3);
      expect(shiftedCell(1, 1)).toMatchObject({comment: {author: '周', text: ' 空白格\n第二行 '}});
      expect(shiftedCell(59, 26)).toMatchObject({comment: {author: 'Lin & Co.', text: 'Keep <0007> & text'}});
      if (delta > 0) expect(shiftedCell(0, 0)).toMatchObject({comment: {author: 'Lin & Co.', text: 'Remove with origin'}});
      expect(shiftedCell(49, 25)?.value).toEqual({ type: 'Text', value: 'Viewport edge' });
      expect(shiftedCell(59, 26)).toMatchObject({ value: { type: 'Text', value: '0007' }, format: { bold: true } });
      const row = 59 + (byRow ? delta : 0);
      const col = 26 + (byRow ? 0 : delta);
      expect(sheets[0].row_heights).toEqual({ [row]: 64 });
      expect(sheets[0].column_widths).toEqual({ [col]: 180 });
      expect(sheets[0].merged_cells).toEqual([{ start: { row, col }, end: { row: row + 1, col: col + 1 } }]);
      expect(sheets[1].cells).toEqual(document.content.sheets[1].cells);
      const output = await request.post(`${url}/export/xlsx`, { headers });
      expect(output.ok()).toBeTruthy();
      const bytes = await output.body();
      const name = `${action.replace(' ', '-')}.xlsx`;
      const contentType = 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet';
      await testInfo.attach('sparse-structure.xlsx', {contentType, body: await readFile(
        resolve(__dirname, '../../crates/export/tests/fixtures/sparse-structure.xlsx'))});
      await testInfo.attach(name, {contentType, body: bytes});
      const upload = await postOffice(request, {
        headers, multipart: {file: {name, mimeType: 'application/octet-stream', buffer: bytes}},
      });
      expect(upload.status(), await upload.text()).toBe(201);
      const restored = (await upload.json()).data;
      const response = await request.get(`/api/v1/documents/${restored.document_id}`, {headers});
      expect(response.ok()).toBeTruthy();
      const reopened = (await response.json()).data.content.sheets;
      const notes = (sheet: any) => sheet.cells.filter(([, cell]: any) => cell.comment)
        .map(([point, cell]: any) => [point.row, point.col, cell.comment]).sort();
      expect(reopened.map(notes)).toEqual(sheets.map(notes));
      expect(notes(reopened[1])).toEqual([[59, 26, {kind: 'note', author: 'Pat', text: 'Same address'}]]);
      await testInfo.attach('browser-notes.json', {contentType: 'application/json', body: JSON.stringify({
        result: 'passed', browser: browserName, browser_version: browser.version(),
        action, name, notes: reopened.map(notes),
      })});
    });
  }

  test('XLSX threaded replies survive row insertion and reimport', async ({page, request, browserName, browser}, info) => {
    const {headers, file, document} = await imported(page, request, 'xlsx', 'threads');
    const url = `/api/v1/documents/${file.document_id}`;
    const people = document.content.metadata.comment_people;
    const id = (n: number) => 'abcdef00-1111-4222-8333-' + String(n).padStart(12, '0');
    expect(Object.keys(people).sort()).toEqual([id(1),id(2),id(3)]);
    expect(people[id(1)]).toMatchObject({display_name:'Lee', user_id:'user-1'});
    expect(people[id(3)]).toMatchObject({display_name:'Lee', user_id:'user-3'});
    const threads = (data: any) => data.sheets.map((sheet: any) => sheet.cells
      .filter(([, c]: any) => c.comment?.kind === 'thread')
      .map(([point, c]: any) => ({...point, messages:c.comment.messages})));
    const original = threads(document.content);
    expect(original[0]).toMatchObject([{row:1, col:1, messages:[
      {id:id(10), parent_id:null, person_id:id(1), text:'See @赵 & <check>', done:true,
        mentions:[{person_id:id(2), id:id(31), start:4, length:2}]},
      {id:id(11), parent_id:id(10), person_id:id(2), text:'已审核'},
      {id:id(12), parent_id:id(11), person_id:id(3), text:' Third\nline '},
    ]}]);
    expect(original[1]).toMatchObject([{row:59, col:26, messages:[{id:id(20),text:'Other tab',done:false}]}]);
    await navigateCalc(page, { id:file.document_id });
    await expect(page.getByRole('button', { name: 'A1', exact: true })).toHaveText('Origin');
    await page.getByRole('button', { name: 'Insert row', exact: true }).first().click();
    const current = async (path: string) => (await (await request.get(path,{headers})).json()).data;
    await expect.poll(async () => (await current(url)).version).toBeGreaterThan(document.version);
    await expect(page.locator('.save-status')).toHaveText('Saved');
    await navigateCalc(page, 'reload');
    await expect(page.getByRole('button', { name: 'A2', exact: true })).toHaveText('Origin');
    const shifted = [[{...original[0][0], row:2}], original[1]];
    expect(threads((await current(url)).content)).toEqual(shifted);
    const download = await request.post(url + '/export/xlsx', {headers});
    expect(download.ok()).toBeTruthy();
    const buffer = await download.body();
    const contentType = 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet';
    const name = 'threads-edited.xlsx';
    const upload = await postOffice(request, {
      headers, multipart: {file: {name, mimeType:contentType, buffer}},
    });
    expect(upload.status(), await upload.text()).toBe(201);
    const restored = await current('/api/v1/documents/' + (await upload.json()).data.document_id);
    expect(threads(restored.content)).toEqual(shifted);
    expect(restored.content.metadata.comment_people).toEqual(people);
    await info.attach('threads.xlsx',{contentType,body:await readFile(resolve(__dirname,'../../crates/export/tests/fixtures/threads.xlsx'))});
    await info.attach(name,{contentType,body:buffer});
    await info.attach('browser-threads.json',{contentType:'application/json',body:JSON.stringify({
      result:'passed',browser:browserName,browser_version:browser.version(),threads:threads(restored.content),people
    })});
  });

  async function exportedPdf(page: Page, request: APIRequestContext, documentId: string, headers: Record<string, string>, output: string) {
    const response = await request.post(`/api/v1/documents/${documentId}/export/pdf`, { headers, timeout: 90_000 });
    expect(response.status(), response.ok() ? undefined : await response.text()).toBe(200);
    const bytes = await response.body();
    await writeFile(output, bytes);
    // Inspect the real generated PDF, including page placement and bitmap
    // operators. A successful response alone cannot detect clipping or loss.
    // Parse the artifact independently of the app's browser worker lifecycle.
    // This also keeps PDF decoding out of the editor's page/context.
    const canvas = require('@napi-rs/canvas');
    Object.assign(globalThis, { DOMMatrix: canvas.DOMMatrix, ImageData: canvas.ImageData, Path2D: canvas.Path2D });
    const pdfjs = await import(pathToFileURL(require.resolve('pdfjs-dist/legacy/build/pdf.mjs')).href);
    const task = pdfjs.getDocument({ data: new Uint8Array(bytes),
      cMapUrl: pathToFileURL(resolve(__dirname, '../node_modules/pdfjs-dist/cmaps/')).href + '/', cMapPacked: true,
      standardFontDataUrl: pathToFileURL(resolve(__dirname, '../node_modules/pdfjs-dist/standard_fonts/')).href + '/' });
    const document = await task.promise;
    try {
      const pages = [];
      let images = 0;
      for (let index = 1; index <= document.numPages; index++) {
        const page = await document.getPage(index);
        const content = await page.getTextContent();
        pages.push(content.items.map((item: any) => item.str || '').join('').replace(/\s+/g, ''));
        const operators = await page.getOperatorList();
        images += operators.fnArray.filter((op: number) => [pdfjs.OPS.paintImageXObject, pdfjs.OPS.paintInlineImageXObject, pdfjs.OPS.paintImageXObjectRepeat].includes(op)).length;
      }
      return { pages, images };
    } finally { await task.destroy(); }
  }

  test('DOCX preserves table visibility, merges, explicit pages and running text', async ({ page, request }, testInfo) => {
    const { headers, file, document } = await imported(page, request, 'docx');
    await page.goto(`/writer/${file.document_id}`);
    const editor = page.getByRole('textbox', { name: 'Document body', exact: true });
    await expect(editor).toContainText('中英文文档排版核对');
    const titleCell = editor.locator('td').filter({ hasText: '合并标题' });
    await expect(titleCell).toHaveAttribute('colspan', '3');
    await expect(titleCell).toHaveCSS('vertical-align', 'middle');
    await expect(titleCell).toHaveCSS('padding-top', '6.66667px');
    await expect(titleCell).toHaveCSS('padding-left', '6.66667px');
    expect(await titleCell.evaluate(element => {
      const color = getComputedStyle(element).backgroundColor;
      return color !== 'rgba(0, 0, 0, 0)' && color !== 'rgb(255, 255, 255)';
    })).toBe(true);
    await expect(editor.locator('td').filter({ hasText: '跨两行' })).toHaveAttribute('rowspan', '2');
    const inline = editor.locator('[data-writer-picture] img');
    await expect(inline).toHaveCount(1);
    await expect.poll(() => inline.evaluate((picture: HTMLImageElement) => {
      if (!picture.complete || !picture.naturalWidth) return Infinity;
      const frame = picture.closest('p')!.getBoundingClientRect();
      const image = picture.getBoundingClientRect();
      return Math.abs(frame.left + frame.width / 2 - image.left - image.width / 2);
    })).toBeLessThan(1.5);
    expect(document.content.body.some((block: any) => block.type === 'PageBreak')).toBe(true);
    // The source's hard page break starts this heading at the 19.05mm top
    // margin. A tiny pagination decoration must not add its heading margin.
    await expect.poll(() => page.evaluate(() => {
      const heading = [...document.querySelectorAll('.writer-body h1')]
        .find(element => element.textContent === '第二页表格与段落');
      const secondPage = document.querySelectorAll('.writer-physical-page')[1];
      return heading && secondPage
        ? Math.abs(heading.getBoundingClientRect().top - secondPage.getBoundingClientRect().top - 72)
        : Infinity;
    })).toBeLessThan(1);
    await expect(page.locator('.writer-page-header').first()).toContainText('Office rendering audit');
    const footers = page.locator('.writer-page-footer');
    await expect(footers.nth(0)).toHaveText('Synthetic fixture 页码 1');
    await expect(footers.nth(1)).toHaveText('Synthetic fixture 页码 2');
    for (const index of [0, 1]) {
      await expect(footers.nth(index).locator(':scope > div')).toHaveCSS('text-align', 'right');
    }
    await page.screenshot({ path: testInfo.outputPath('docx-editor.png') });
    const pdf = await exportedPdf(page, request, file.document_id, headers, testInfo.outputPath('docx.pdf'));
    expect(pdf.pages).toHaveLength(2);
    expect(pdf.pages[0]).not.toContain('第二页表格与段落');
    expect(pdf.pages[1]).toContain('第二页表格与段落');
    expect(pdf.pages[1]).toContain('合并标题');
    for (const text of pdf.pages) expect(text).toContain('文档渲染核对');
    expect(pdf.pages[0]).toContain('页码1');
    expect(pdf.pages[1]).toContain('页码2');
    expect(pdf.images).toBeGreaterThan(0);
    await editor.click();
    await page.keyboard.press('Control+End');
    await page.keyboard.type(' 已编辑');
    await page.keyboard.press('Control+s');
    await expect.poll(async () => {
      const saved = (await (await request.get(`/api/v1/documents/${file.document_id}`, { headers })).json()).data;
      return { version: saved.version >= 2, language: saved.content.professional.language,
        eastAsia: saved.content.professional.east_asia_language };
    }, { timeout: 15_000 }).toEqual({ version: true, language: 'en-US', eastAsia: 'en-US' });
    await page.reload();
    await expect(editor).toContainText('已编辑');
  });

  test('XLSX displays imported formats, text layout and drawings and exports intact columns', async ({ page, request }, testInfo) => {
    const { headers, file } = await imported(page, request, 'xlsx');
    await navigateCalc(page, { id:file.document_id });
    const cell = (address: string) => page.getByRole('button', { name: address, exact: true });
    await expect(cell('B5')).toHaveText('2026-11-01');
    await expect(cell('C5')).toHaveText('¥1,234.56');
    await expect(cell('D5')).toHaveText('5.0%');
    await expect(cell('C7')).toHaveText('(¥300.00)');
    await expect(cell('C6').locator('xpath=ancestor::td[1]')).toHaveCSS('background-color', 'rgb(220, 252, 231)');
    await expect(cell('C6')).toHaveCSS('background-color', 'rgba(0, 0, 0, 0)');
    expect(await cell('F5').evaluate(element => ['normal', 'pre-wrap', 'break-spaces'].includes(getComputedStyle(element).whiteSpace))).toBe(true);
    const fontSize = await cell('C5').evaluate(element => parseFloat(getComputedStyle(element).fontSize));
    expect(fontSize).toBeCloseTo(11 * 4 / 3, 1);
    const drawing = page.locator('img.calc-sheet-drawings[alt="Worksheet drawings"]');
    await expect(drawing).toBeVisible();
    const drawingSvg = await drawing.evaluate((image: HTMLImageElement) => decodeURIComponent(escape(atob(image.src.split(',')[1]))));
    expect(drawingSvg).toContain('<image');
    expect(drawingSvg).toContain('每月活动数量');
    expect(drawingSvg).toContain('worksheet-chart-background');
    await cell('A5').dblclick();
    await page.getByRole('textbox', { name: 'Edit A5', exact: true }).fill('南京培训（已编辑）');
    await page.keyboard.press('Control+s');
    await expect.poll(async () => {
      const saved = (await (await request.get(`/api/v1/documents/${file.document_id}`, { headers })).json()).data.content;
      return { text: saved.sheets[0].cells.find(([position]: any) => position.row === 4 && position.col === 0)?.[1].value.value,
        images: saved.sheets[0].images?.length, charts: saved.sheets[0].charts?.length };
    }).toEqual({ text: '南京培训（已编辑）', images: 1, charts: 1 });
    await navigateCalc(page, 'reload');
    await expect(cell('C5')).toHaveText('¥1,234.56');
    await expect(drawing).toBeVisible();
    await page.screenshot({ path: testInfo.outputPath('xlsx-editor.png') });
    const pdf = await exportedPdf(page, request, file.document_id, headers, testInfo.outputPath('xlsx.pdf'));
    expect(pdf.pages.length).toBeLessThanOrEqual(4);
    const text = pdf.pages.join('');
    expect(text).toContain('2026-11-01');
    expect(text).toContain('¥1,234.56');
    expect(text).toContain('5.0%');
    expect(text).toContain('净额（元）');
    expect(text).toContain('说明');
    expect(pdf.images).toBeGreaterThan(0);
  });

  test('PPTX retains table geometry and chart meaning in both editor and PDF', async ({ page, request }, testInfo) => {
    const { headers, file, document } = await imported(page, request, 'pptx');
    expect(document.content.slides).toHaveLength(4);
    const table = document.content.slides[1].elements.find((element: any) => element.type === 'Table');
    expect(table.cells[0].column_span).toBe(3);
    await page.goto(`/slides/${file.document_id}`);
    await page.locator('.slide-canvas').waitFor({ timeout: 30_000 });
    await expect(page.locator('.slide-thumbnail')).toHaveCount(4);
    const thirdSlide = page.locator('.slide-thumbnail').nth(2);
    await thirdSlide.click();
    await expect(thirdSlide).toHaveClass(/\bactive\b/);
    await expect.poll(() => page.locator('.slide-canvas img').evaluateAll((images: HTMLImageElement[], labels) => {
      if (!images.every(image => image.complete && image.naturalWidth > 0)) return labels;
      const svg = images.filter(image => image.src.startsWith('data:image/svg+xml;base64,'))
        .map(image => new TextDecoder().decode(Uint8Array.from(atob(image.src.split(',')[1]), c => c.charCodeAt(0))))
        .join('');
      return labels.filter(label => !svg.includes(label));
    }, ['收入对比', '计划 Plan', '实际 Actual', '50%'])).toEqual([]);
    await page.screenshot({ path: testInfo.outputPath('pptx-chart-editor.png') });
    const pdf = await exportedPdf(page, request, file.document_id, headers, testInfo.outputPath('pptx.pdf'));
    expect(pdf.pages).toHaveLength(4);
    expect(pdf.pages[1]).toContain('季度报告');
    expect(pdf.pages[2]).toContain('收入对比');
    expect(pdf.pages[2]).toContain('计划Plan');
    expect(pdf.pages[2]).toContain('50%');
    expect(pdf.images).toBeGreaterThan(0);
  });
});
