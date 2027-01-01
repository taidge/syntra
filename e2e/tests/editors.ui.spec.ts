import { execFileSync } from 'node:child_process';
import { writeFile } from 'node:fs/promises';
import { resolve } from 'node:path';
import { randomUUID } from 'node:crypto';
import { test } from './office-inputs';
import { expect, Page, APIRequestContext } from '@playwright/test';

import { queuedExport } from './helpers';

const APP_BASE = (process.env.API_URL || 'http://localhost:3000').replace(/\/$/, '');
const API_BASE = `${APP_BASE}/api/v1`;
type EditorKind = 'writer' | 'slides' | 'whiteboard';
interface Fixture { id: string; token: string; user: Record<string, unknown> }

async function createDocument(request: APIRequestContext, kind: EditorKind): Promise<Fixture> {
  const suffix = `${Date.now()}_${Math.random().toString(36).slice(2, 9)}`;
  const registered = await request.post(`${API_BASE}/auth/register`, {
    data: { username: `editor_${suffix}`, email: `editor_${suffix}@test.local`, password: 'Test1234!' },
  });
  expect(registered.ok()).toBeTruthy();
  const { token, user } = (await registered.json()).data;
  const created = await request.post(`${API_BASE}/documents`, {
    headers: { Authorization: `Bearer ${token}` }, data: { name: `Glory ${kind}`, document_type: kind },
  });
  expect(created.ok()).toBeTruthy();
  return { id: (await created.json()).data.id, token, user };
}
async function documentContent(request: APIRequestContext, fixture: Fixture) {
  const response = await request.get(`${API_BASE}/documents/${fixture.id}`, {
    headers: { Authorization: `Bearer ${fixture.token}` },
  });
  expect(response.ok()).toBeTruthy();
  return (await response.json()).data.content;
}
async function openEditor(page: Page, fixture: Fixture, kind: EditorKind) {
  await page.addInitScript(({ token, user }) => {
    localStorage.setItem('syntra.auth', JSON.stringify({ token, user }));
    localStorage.setItem('locale', 'en');
  }, fixture);
  await page.goto(`${APP_BASE}/${kind}/${fixture.id}`);
  await expect(page.locator('.save-status')).toHaveText('All changes saved', { timeout: 30_000 });
}
function writerText(content: any): string {
  return content.body.filter((block: any) => Array.isArray(block.runs))
    .map((block: any) => block.runs.map((run: any) => run.text).join('')).join('\n');
}
function slideText(content: any, index: number, element = 0): string | undefined {
  return content.slides[index]?.elements[element]?.content.map((run: any) => run.text).join('');
}
function boardElements(content: any): any[] {
  return content.layers.flatMap((layer: any) => layer.elements);
}

test.describe('Glory document editors @ui', () => {
  const targets = {
    writer: { server: ['docx', 'pdf', 'html', 'md', 'txt', 'json'], browser: [] },
    slides: { server: ['pptx', 'pdf', 'json'], browser: [] },
    whiteboard: { server: ['pdf', 'json'], browser: ['svg', 'png'] },
  };
  for (const kind of Object.keys(targets) as EditorKind[]) {
    test(kind + ' export menu matches API capabilities', async ({ page, request }) => {
      const { server, browser } = targets[kind];
      const caps = await request.get(API_BASE + '/capabilities');
      expect((await caps.json()).data.features.exports[kind]).toEqual({ server, browser });
      const fixture = await createDocument(request, kind);
      const headers = { Authorization: 'Bearer ' + fixture.token };
      const url = API_BASE + '/documents/' + fixture.id + '/export/';
      for (const ext of [...server, ...browser]) {
        if (ext === 'pdf') continue; // PDF uses its own renderer integration suite.
        const response = await request.post(url + ext, { headers });
        expect(response.status(), ext).toBe(server.includes(ext) ? 200 : 400);
      }
      await openEditor(page, fixture, kind);
      for (const ext of browser) {
        await expect(page.getByRole('button', { name: ext.toUpperCase(), exact: true })).toBeVisible();
      }
      await page.getByRole('menuitem', { name: 'File', exact: true }).click();
      await page.getByRole('menuitem', { name: 'Export', exact: true }).press('ArrowRight');
      const choices = page.getByRole('menu').filter({
        has: page.getByRole('menuitem', { name: 'JSON', exact: true }),
      }).last();
      await expect(choices.getByRole('menuitem')).toHaveText(server.map(ext => ext.toUpperCase()));
    });
  }

  test('Writer edits survive autosave and reload while native styles and tables stay intact', async ({ page, request }) => {
    const fixture = await createDocument(request, 'writer');
    const content = await documentContent(request, fixture);
    content.body = [
      { type: 'Paragraph', id: '48c1539b-d723-4ca6-a601-c3d3e3787341', alignment: 'Left',
        spacing: { before: 0, after: 8, line_height: 1.15 },
        runs: [{ text: 'Legacy text', bold: false, italic: false, underline: true, strikethrough: false,
          font_family: 'Georgia', font_size: 22, color: '#123456', background_color: null,
          link: null, superscript: false, subscript: false }] },
      { type: 'Table', id: '7ab041ae-61e7-4146-9b52-9efef8e14f31', rows: [], column_widths: [120] },
    ];
    const seeded = await request.put(`${API_BASE}/documents/${fixture.id}`, {
      headers: { Authorization: `Bearer ${fixture.token}` }, data: { content, expected_version: 1 },
    });
    expect(seeded.ok()).toBeTruthy();
    await openEditor(page, fixture, 'writer');
    const editor = page.getByRole('textbox', { name: 'Document body', exact: true });
    await expect(editor).toContainText('Legacy text');
    await editor.fill('Glory Writer saved 世界');
    await expect.poll(async () => writerText(await documentContent(request, fixture)), { timeout: 15_000 })
      .toBe('Glory Writer saved 世界');
    const saved = await documentContent(request, fixture);
    expect(saved.body[1]).toEqual(content.body[1]);
    expect(saved.body[0].id).toBe(content.body[0].id);
    for (const run of saved.body[0].runs) {
      expect(run.underline).toBe(true);
      expect(run.font_family).toBe('Georgia');
      expect(run.color).toBe('#123456');
    }
    await page.reload();
    await expect(page.locator('.save-status')).toHaveText('All changes saved');
    await expect(page.getByRole('textbox', { name: 'Document body', exact: true })).toContainText('Glory Writer saved 世界');
  });

  test('PPTX mixed paragraph overflow keeps line 513 and paragraph 258 @ui', async ({ page, request, browser, browserName }) => {
    test.setTimeout(120_000);
    const fixture = await createDocument(request, 'slides');
    const content = await documentContent(request, fixture);
    const run = (index:number, text:string, rtl = false) => ({
      text, font_size:12, font_family:'Arial', bold:false, italic:false, underline:false, strikethrough:false,
      paragraph:{index, rtl, alignment:'left', line_height_points:index % 2 ? 24 : 18},
    });
    const box = (x:number, height:number, runs:unknown[]) => ({
      type:'TextBox', id:randomUUID(), x, y:108-height, height, width:240, rotation:0, padding:0,
      content:runs, text_layout:{vertical_overflow:'ellipsis', wrap:true, vertical_alignment:'top',
        inset_left:0, inset_right:0, inset_top:0, inset_bottom:0},
    });
    // Alternating 24/32 px lines. The first paragraph consumes two extra
    // lines. Twelve spare pixels must not reveal part of the next line.
    const bidi = 'ABC אבג 42';
    const lines = Array.from({length:515}, (_,i) => 'Line ' + (i+1)).join('\n');
    content.slides[0].elements = [
      box(0, 129 * 56 + 48 + 12, Array.from({length:265}, (_,i) => run(i, i ? 'Item ' + (i+1) : 'a\nb\nc'))),
      box(260, 513 * 24 + 12, [run(0,lines), run(1,'footer')]),
      box(520, 36, [run(0,bidi), run(1,'hidden')]),
      box(780, 36, [run(0,bidi,true), run(1,'hidden')]),
      box(1040, 60, [run(0,bidi + '\n' + bidi + '\nhidden',true)]),
      {...box(0,32,[run(1,'Item 258…')]),y:128},
      {...box(260,24,[run(0,'Line 513…')]),y:136},
      {...box(520,24,[run(0,bidi + '…')]),y:136},
      {...box(780,24,[run(0,bidi + '…',true)]),y:136},
      {...box(1040,24,[run(0,bidi + '…',true)]),y:136},
    ];
    const seeded = await request.put(`${API_BASE}/documents/${fixture.id}`, {
      headers: { Authorization: `Bearer ${fixture.token}` }, data: { content, expected_version: 1 },
    });
    expect(seeded.ok()).toBeTruthy();
    await openEditor(page, fixture, 'slides');
    // Inspect the exact SVG inside the thumbnail at its intrinsic scale.
    await page.getByRole('img', {name:'Slide thumbnail',exact:true}).evaluate(async (img:HTMLImageElement) => {
      await img.decode();
      const bytes = Uint8Array.from(atob(img.src.split(',')[1]), c => c.charCodeAt(0));
      const svg = new DOMParser().parseFromString(new TextDecoder().decode(bytes),'image/svg+xml').documentElement;
      svg.id = 'overflow-proof';
      svg.setAttribute('style','position:fixed;top:0;left:0;visibility:hidden');
      document.body.append(svg);
    });
    const boxes = page.locator('#overflow-proof foreignObject');
    await expect(boxes).toHaveCount(10);
    const result = await boxes.evaluateAll(elements => elements.slice(0,5).map(element => {
      const scale = (element as SVGGraphicsElement).getScreenCTM()!.d;
      const shown = Array.from(element.querySelectorAll<HTMLElement>('.slide-clamp'))
        .filter(node => node.getBoundingClientRect().height > 0);
      const last = shown.at(-1)!;
      return {
        direction:getComputedStyle(last.querySelector('span')!).direction,
        paragraphs:shown.length, last:last.querySelector('span')!.textContent!.split('\n')[0],
        lines:getComputedStyle(last).webkitLineClamp,
        bottom:Math.round((last.getBoundingClientRect().bottom - element.getBoundingClientRect().top) / scale),
        marker:last.querySelector('.slide-tail')
          ? getComputedStyle(last.querySelector('.slide-tail')!).display
          : getComputedStyle(last.firstElementChild!, '::before').content,
      };
    }));
    expect(result).toEqual([
      {direction:'ltr', paragraphs:258, last:'Item 258', lines:'1', bottom:7272, marker:'block'},
      {direction:'ltr', paragraphs:1, last:'Line 1', lines:'513', bottom:12312, marker:'block'},
      {direction:'ltr', paragraphs:1, last:bidi, lines:'1', bottom:24, marker:'block'},
      {direction:'rtl', paragraphs:1, last:bidi, lines:'1', bottom:24, marker:'"…"'},
      {direction:'rtl', paragraphs:1, last:bidi, lines:'2', bottom:48, marker:'"…"'},
    ]);

    // Render the unmodified image too. The reference row has a literal
    // ellipsis where the last complete line should end, 64 pixels below.
    await page.getByRole('img', {name:'Slide thumbnail',exact:true}).evaluate(async (img:HTMLImageElement) => {
      document.getElementById('overflow-proof')!.remove();
      const native = img.cloneNode() as HTMLImageElement;
      native.style.cssText = 'position:fixed;top:0;left:0;z-index:100000;max-width:none;max-height:none';
      native.style.width = img.naturalWidth + 'px';
      native.style.height = img.naturalHeight + 'px';
      document.body.append(native);
      await native.decode();
    });
    const info = test.info();
    const save = async (ext:string, body:Buffer) => {
      const path = info.outputPath('overflow.' + ext);
      await writeFile(path,body);
      const contentType = ext === 'png' ? 'image/png' : ext === 'pdf' ? 'application/pdf'
        : 'application/vnd.openxmlformats-officedocument.presentationml.presentation';
      await info.attach('overflow.' + ext, {body,contentType});
    };
    await save('png',await page.screenshot({clip:{x:0,y:0,width:1280,height:184}}));
    for (const ext of ['pptx','pdf']) {
      const response = await request.post(`${API_BASE}/documents/${fixture.id}/export/${ext}`, {
        headers:{Authorization:`Bearer ${fixture.token}`}, timeout:60_000,
      });
      expect(response.status()).toBe(200);
      await save(ext,await response.body());
    }
    const checks = execFileSync(process.platform === 'win32' ? 'python' : 'python3',[
      '-B',resolve(__dirname,'../../crates/export/tests/verify_text_edges.py'),info.outputDir,
    ]);
    await info.attach('browser-overflow.json',{contentType:'application/json',body:Buffer.from(JSON.stringify({
      result:'passed',browser:browserName,browser_version:browser.version(),checks:JSON.parse(checks.toString()),
    }))});
  });

  test('Changing speaker notes leaves both blank slides free of generated text boxes', async ({ page, request }) => {
    const fixture = await createDocument(request, 'slides');
    const content = await documentContent(request, fixture);
    content.slides[0].layout = 'Blank';
    content.slides.push({ ...content.slides[0], id: '35edf612-887a-412e-9e18-da0820b18d3e' });
    const seeded = await request.put(`${API_BASE}/documents/${fixture.id}`, {
      headers: { Authorization: `Bearer ${fixture.token}` }, data: { content, expected_version: 1 },
    });
    expect(seeded.ok()).toBeTruthy();
    await openEditor(page, fixture, 'slides');
    await page.getByRole('button', { name: 'Content', exact: true }).click();
    await page.getByRole('textbox', { name: 'Speaker notes', exact: true }).fill('Only these notes change');
    content.slides[0].notes = 'Only these notes change';
    await expect.poll(async () => (await documentContent(request, fixture)).slides, { timeout: 15_000 })
      .toEqual(content.slides);
  });

  test('Slides saves title, body, notes and newly created slides', async ({ page, request }) => {
    const fixture = await createDocument(request, 'slides');
    await openEditor(page, fixture, 'slides');
    await page.getByRole('button', { name: 'Content', exact: true }).click();
    const transition = page.getByRole('combobox', { name: 'Transition', exact: true });
    await transition.selectOption('fade');
    await expect.poll(async () => (await documentContent(request, fixture)).slides[0].transition)
      .toEqual({ effect:{kind:'fade', through_black:false}, duration_ms:500, speed:null,
        advance_after_ms:null, advance_on_click:true });
    await transition.selectOption('none');
    await expect.poll(async () => (await documentContent(request, fixture)).slides[0].transition).toBeNull();
    await page.getByRole('textbox', { name: 'Slide title', exact: true }).fill('Quarterly review');
    await page.getByRole('textbox', { name: 'Slide body', exact: true }).fill('Revenue grew 世界');
    await page.getByRole('textbox', { name: 'Speaker notes', exact: true }).fill('Discuss the margin');
    await expect.poll(async () => {
      const saved = await documentContent(request, fixture);
      return [slideText(saved, 0), slideText(saved, 0, 1), saved.slides[0]?.notes];
    }, { timeout: 15_000 }).toEqual(['Quarterly review', 'Revenue grew 世界', 'Discuss the margin']);
    await page.getByRole('button', { name: 'New slide', exact: true }).click();
    await page.getByRole('textbox', { name: 'Slide title', exact: true }).fill('Next quarter');
    await expect.poll(async () => {
      const saved = await documentContent(request, fixture);
      return [saved.slides.length, slideText(saved, 0), slideText(saved, 1)];
    }, { timeout: 15_000 }).toEqual([2, 'Quarterly review', 'Next quarter']);
    await page.reload();
    await expect(page.locator('.save-status')).toHaveText('All changes saved');
    await page.getByRole('button', { name: 'Content', exact: true }).click();
    await expect(page.getByRole('textbox', { name: 'Slide title', exact: true })).toHaveValue('Quarterly review');
    await page.locator('.slide-thumbnail').nth(1).click();
    await expect(page.getByRole('textbox', { name: 'Slide title', exact: true })).toHaveValue('Next quarter');
  });

  test('Whiteboard long paths keep transparent pixels, closing edges and taps', async ({ page, request, browser, browserName }, info) => {
    const { randomUUID } = await import('node:crypto');
    const { readFile } = await import('node:fs/promises');
    const { createCanvas, loadImage } = await import('@napi-rs/canvas');
    const fixture = await createDocument(request, 'whiteboard');
    const endpoint = API_BASE + '/documents/' + fixture.id;
    const headers = { Authorization: 'Bearer ' + fixture.token };
    const content = await documentContent(request, fixture);
    const fileId = (await (await request.get(endpoint, { headers })).json()).data.file_id;
    const point = (x: number, y: number) => ({ x, y, pressure: null });
    const path = (points: ReturnType<typeof point>[], closed: boolean) => ({
      type: 'Path', id: randomUUID(), points, stroke_color: '#ff0000', stroke_width: 8, closed, fill_color: null,
    });
    const points = Array.from({ length: 4097 }, (_, i) => point(16 + i / 16, 24));
    points.push(point(272, 120), point(16, 120));
    const layer = content.layers[0];
    Object.assign(content, { canvas_width: 320, canvas_height: 144, background_color: 'transparent', layers: [
      { ...layer, opacity: 0.5, elements: [path(points, true)] },
      { ...layer, id: randomUUID(), opacity: 1, elements: [path([point(300, 72)], false)] },
    ] });
    const saved = await request.put(endpoint, { headers, data: { content, expected_version: 1 } });
    expect(saved.status(), await saved.text()).toBe(200);
    await openEditor(page, fixture, 'whiteboard');
    const inspect = async (bytes: Buffer) => {
      const image = await loadImage(bytes);
      expect([image.width, image.height]).toEqual([320, 144]);
      const ctx = createCanvas(320, 144).getContext('2d');
      ctx.drawImage(image, 0, 0);
      const rgba = ctx.getImageData(0, 0, 320, 144).data;
      const alpha = (x: number, y: number) => rgba[(y * 320 + x) * 4 + 3];
      let minX = 320, minY = 144, maxX = -1, maxY = -1, errors = 0;
      for (let y = 0; y < 144; y++) for (let x = 0; x < 320; x++) {
        // Signed distance to the rectangle's centreline, with round outside corners.
        const dx = Math.abs(x + 0.5 - 144) - 128, dy = Math.abs(y + 0.5 - 72) - 48;
        const line = Math.abs(Math.hypot(Math.max(0, dx), Math.max(0, dy)) + Math.min(0, Math.max(dx, dy)));
        const dot = Math.hypot(x + 0.5 - 300, y + 0.5 - 72);
        const a = alpha(x, y);
        if (a && x < 288) {
          minX = Math.min(x, minX); minY = Math.min(y, minY);
          maxX = Math.max(x, maxX); maxY = Math.max(y, maxY);
        }
        // Skip only the half-covered edge pixels. Alpha inside each object is independent.
        if (line < 3.25 && Math.abs(a - 127.5) > 1.5 || dot < 3.25 && a !== 255 ||
            Math.min(line, dot) > 4.75 && a !== 0) errors++;
      }
      return { bounds: [minX, minY, maxX, maxY], errors };
    };
    for (const format of ['SVG', 'PNG']) {
      const rejected = await request.post(endpoint + '/export/' + format.toLowerCase(), { headers });
      expect(rejected.status()).toBe(400);
      const diagnostics = (await rejected.json()).error.diagnostics;
      expect(diagnostics[0].category).toBe('unsupported');
      const queued = await queuedExport(request, headers, fileId, format.toLowerCase());
      expect(queued.job).toMatchObject({ status: 'failed', diagnostics });
      expect(queued.job.output_path == null).toBe(true);
      expect(queued.download.status()).toBe(400);
      expect((await queued.download.json()).error.diagnostics).toEqual(diagnostics);
      const download = page.waitForEvent('download');
      await page.getByRole('button', { name: format, exact: true }).click();
      const bytes = await readFile(await (await download).path());
      await info.attach('path.' + format.toLowerCase(), { body: bytes, contentType: format === 'SVG' ? 'image/svg+xml' : 'image/png' });
      expect(await inspect(bytes), format).toEqual({ bounds: [12, 20, 275, 123], errors: 0 });
      if (format === 'SVG') {
        const xml = bytes.toString();
        expect(xml.match(/ L /g)).toHaveLength(4098);
        expect(xml).toContain(' L 16.0625 24 ');
        for (const changed of [xml.replace(' Z"', '"'), xml.replace('transparent', 'white'),
          xml.replace('opacity="0.5"', 'opacity="1"')]) {
          expect((await inspect(Buffer.from(changed))).errors).toBeGreaterThan(100);
        }
      }
    }
    const native = await request.post(endpoint + '/export/json', { headers });
    expect(await native.json()).toEqual(content);
    const queued = await queuedExport(request, headers, fileId, 'json');
    expect(queued.job.status).toBe('completed');
    expect(await queued.download.body()).toEqual(await native.body());
    await info.attach('browser-paths.json', { contentType: 'application/json', body: JSON.stringify({
      result: 'passed', browser: browserName, browser_version: browser.version(),
    }) });
  });

  test('Whiteboard downloads preserve every pixel across layer merges', async ({ page, request }) => {
    test.setTimeout(180_000);
    const { execFileSync } = await import('node:child_process');
    const { randomUUID } = await import('node:crypto');
    const { readFile } = await import('node:fs/promises');
    const { createCanvas, loadImage } = await import('@napi-rs/canvas');
    const fixture = await createDocument(request, 'whiteboard');
    const original = await documentContent(request, fixture);
    const rectangle = (color: string, x: number, width: number, y = 0) => ({
      type: 'Rectangle', id: randomUUID(), fill_color: color, x, y, width, height: 600 - y,
      rotation: 0, stroke_color: color, stroke_width: 0, corner_radius: 0,
    });
    const layer = (opacity: number, ...elements: ReturnType<typeof rectangle>[]) => ({
      id: randomUUID(), name: 'Layer', visible: true, locked: false, opacity, elements,
    });
    Object.assign(original, { canvas_width: 800, canvas_height: 600, background_color: '#ffffff',
      layers: [
        layer(1, rectangle('#ffff00', 0, 400)),
        layer(1, rectangle('#000000', 0, 200)),
        layer(0.5, rectangle('#ff0000', -80, 600), rectangle('#ff0000', 320, 480)),
        layer(0.25, rectangle('#00ff00', 150, 300, 300), rectangle('#00ff00', 350, 300, 300)),
        { ...layer(1, rectangle('#0000ff', 0, 800)), visible: false },
      ],
    });
    const merged = JSON.parse(execFileSync('cargo', ['run', '--quiet', '--locked', '--release',
      '-p', 'syntra-doc-engine', '--example', 'flatten_whiteboard'],
      { input: JSON.stringify(original), encoding: 'utf8', timeout: 120_000 }));
    expect(merged.layers.map((l: any) => l.elements.length)).toEqual([2, 2, 2, 1]);

    const download = async (name: string) => {
      const file = page.waitForEvent('download');
      await page.getByRole('button', { name, exact: true }).click();
      return readFile(await (await file).path());
    };
    const raster = async (bytes: Buffer) => {
      const image = await loadImage(bytes);
      expect([image.width, image.height]).toEqual([800, 600]);
      const ctx = createCanvas(800, 600).getContext('2d');
      ctx.drawImage(image, 0, 0);
      return Buffer.from(ctx.getImageData(0, 0, 800, 600).data);
    };
    // Independent source-over oracle. Count each group once even in its
    // overlapping rectangles. Only intermediate alpha rounding may differ.
    const pixelErrors = (pixels: Buffer, tolerance: number) => {
      let differences = 0;
      for (let y = 0; y < 600; y++) for (let x = 0; x < 800; x++) {
        const green = y >= 300 && x >= 150 && x < 650 ? 0.25 : 0;
        const base = x < 200 ? 0 : 255;
        const i = (y * 800 + x) * 4;
        if (Math.abs(pixels[i] - (base + 255) / 2 * (1 - green)) > tolerance ||
            Math.abs(pixels[i + 1] - (base / 2 * (1 - green) + 255 * green)) > tolerance ||
            Math.abs(pixels[i + 2] - (x < 400 ? 0 : 127.5) * (1 - green)) > tolerance ||
            pixels[i + 3] !== 255) differences++;
      }
      return differences;
    };
    const baseline = new Map<string, Buffer>();
    for (const [index, content] of [original, merged].entries()) {
      const seeded = await request.put(`${API_BASE}/documents/${fixture.id}`, {
        headers: { Authorization: `Bearer ${fixture.token}` }, data: { content, expected_version: index + 1 },
      });
      expect(seeded.ok()).toBeTruthy();
      await openEditor(page, fixture, 'whiteboard');
      for (const format of ['SVG', 'PNG']) {
        const bytes = await download(format);
        if (format === 'SVG') {
          expect(bytes.toString()).toContain('viewBox="0 0 800 600"');
          expect(bytes.toString()).not.toContain('#0000ff');
        }
        const pixels = await raster(bytes);
        // Skia SVG rasterization gives 126 for 50% over white (ideal 127.5).
        expect(pixelErrors(pixels, format === 'SVG' ? 2 : 1), format).toBe(0);
        if (format === 'SVG' && index === 0) {
          // Splitting the red group applies opacity twice in its 200px overlap.
          const split = bytes.toString().replace('<rect x="320"', '</g><g opacity="0.5"><rect x="320"');
          expect(pixelErrors(await raster(Buffer.from(split)), 2)).toBe(200 * 600);
        }
        if (index === 0) baseline.set(format, pixels);
        else expect(pixels.equals(baseline.get(format)!), format).toBe(true);
      }
      await page.goto('about:blank');
    }
  });

  test('Whiteboard drawing saves, undoes, redoes and reloads through the semantic drag host', async ({ page, request }) => {
    const fixture = await createDocument(request, 'whiteboard');
    await openEditor(page, fixture, 'whiteboard');
    await page.getByRole('combobox', { name: 'Drawing tool', exact: true }).selectOption('text');
    await page.getByRole('textbox', { name: 'Text to draw', exact: true }).fill('Saved board note');
    const canvas = page.getByRole('group', { name: 'Whiteboard drawing canvas', exact: true });
    await expect(canvas).toBeVisible();
    await canvas.click({ position: { x: 120, y: 90 } });
    await expect.poll(async () => boardElements(await documentContent(request, fixture)).map(element => element.text), { timeout: 15_000 })
      .toEqual(['Saved board note']);
    await page.getByRole('button', { name: 'Undo', exact: true }).click();
    await expect.poll(async () => boardElements(await documentContent(request, fixture)).length, { timeout: 15_000 }).toBe(0);
    await page.getByRole('button', { name: 'Redo', exact: true }).click();
    await expect.poll(async () => boardElements(await documentContent(request, fixture)).map(element => element.text), { timeout: 15_000 })
      .toEqual(['Saved board note']);
    await page.reload();
    await expect(page.locator('.save-status')).toHaveText('All changes saved');
    await expect(page.getByRole('img', { name: 'Drawing preview', exact: true })).toBeVisible();
    expect(boardElements(await documentContent(request, fixture))[0].text).toBe('Saved board note');
  });
});

for (const kind of ['slides', 'whiteboard'] as const) {
  test(`${kind} loads existing image objects through real positioned browser images`, async ({ page, request }) => {
    const fixture = await createDocument(request, kind);
    const content = await documentContent(request, fixture);
    const imageUrl = `${APP_BASE}/editor-image-fixture.svg`;
    await page.route(imageUrl, route => route.fulfill({
      contentType: 'image/svg+xml', body: '<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20" fill="#2563eb"/></svg>',
    }));
    const image = { type: 'Image', id: '7206d684-f0b6-4b8f-a427-d19fca91d68d', x: 120, y: 80,
      width: 400, height: 200, rotation: 0, url: imageUrl, alt_text: 'Remote fixture image' };
    if (kind === 'slides') {
      content.slides = [{ id: '2a456a6d-4ad1-4087-8e1b-2d556757f11f', elements: [image],
        background: { Solid: '#ffffff' }, transition: null, animations: [], notes: '', layout: 'Blank' }];
    } else {
      content.layers[0].elements = [image];
    }
    const seeded = await request.put(`${API_BASE}/documents/${fixture.id}`, {
      headers: { Authorization: `Bearer ${fixture.token}` }, data: { content, expected_version: 1 },
    });
    expect(seeded.ok()).toBeTruthy();
    await openEditor(page, fixture, kind);
    const rendered = page.getByRole('img', { name: 'Remote fixture image', exact: true });
    await expect(rendered).toBeVisible();
    await expect.poll(() => rendered.evaluate((element: HTMLImageElement) => element.complete && element.naturalWidth === 40)).toBe(true);
    await expect(rendered).toHaveCSS('position', 'absolute');
    if (kind === 'whiteboard') {
      await page.getByRole('menuitem', { name: 'Format', exact: true }).click();
      await page.getByRole('menuitem', { name: 'Properties…', exact: true }).click();
      await page.getByRole('button', { name: '1. Image', exact: true }).click();
      await page.getByRole('textbox', { name: 'Move X', exact: true }).fill('50');
      await page.getByRole('textbox', { name: 'Move Y', exact: true }).fill('0');
      await page.getByRole('button', { name: 'Move selected', exact: true }).click();
      await expect.poll(async () => boardElements(await documentContent(request, fixture))[0].x, { timeout: 15_000 }).toBe(170);
      await page.getByRole('checkbox', { name: 'Visible', exact: true }).uncheck();
      await expect(rendered).toHaveCount(0);
      await expect.poll(async () => (await documentContent(request, fixture)).layers[0].visible, { timeout: 15_000 }).toBe(false);
      await page.getByRole('checkbox', { name: 'Visible', exact: true }).check();
      await expect(rendered).toBeVisible();
      await expect.poll(async () => (await documentContent(request, fixture)).layers[0].visible, { timeout: 15_000 }).toBe(true);
    }
    await page.reload();
    await expect(page.locator('.save-status')).toHaveText('All changes saved');
    await expect(page.getByRole('img', { name: 'Remote fixture image', exact: true })).toBeVisible();
  });
}
