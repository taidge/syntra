import { test, postOffice, chooseOffice } from './office-inputs';
import { scatterProof } from './scatter-proof';
import { expect, type APIRequestContext, type Page } from '@playwright/test';
import { readFile, writeFile } from 'node:fs/promises';
import { resolve } from 'node:path';
import { execFileSync } from 'node:child_process';
import { registerUser, uniqueEmail, uniqueUsername } from './helpers';

const fixture = (name: string) => resolve(__dirname, '../../crates/export/tests/fixtures', name);

async function uploadOffice(page: Page, request: APIRequestContext, file: string) {
  const auth = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Test@12345');
  const headers = { Authorization: `Bearer ${auth.token}` };
  const user = (await (await request.get('/api/v1/auth/me', { headers })).json()).data;
  await page.addInitScript(({ token, user }) => {
    localStorage.setItem('syntra.auth', JSON.stringify({ token, user }));
    localStorage.setItem('locale', 'en');
  }, { token: auth.token, user });
  await page.goto('/files');
  const picker = page.waitForEvent('filechooser');
  await page.getByRole('button', { name: 'Upload', exact: true }).click();
  const uploaded = page.waitForResponse(response => response.url().endsWith('/api/v1/files/upload') && response.request().method() === 'POST');
  await chooseOffice(await picker, file);
  const response = await uploaded;
  expect(response.status()).toBe(201);
  return { upload: (await response.json()).data, headers };
}

test('Office upload displays the conflicting part and downloads unchanged bytes @ui', async ({ page, request }, testInfo) => {
  const buffer = await readFile(fixture('external-formulas.xlsx'));
  const renamed = testInfo.outputPath('wrong.docx');
  await writeFile(renamed, buffer);
  const { upload } = await uploadOffice(page, request, renamed);
  expect(upload.document_id).toBeNull();
  expect(upload.diagnostics).toMatchObject([
    { category: 'invalid_package', part: '[Content_Types].xml', location: '/xl/workbook.xml' },
  ]);
  const notice = page.locator('.import-warning').filter({ hasText: 'wrong.docx' });
  await expect(notice).toContainText('[Content_Types].xml [/xl/workbook.xml]');
  const download = page.waitForEvent('download');
  await notice.getByRole('button', { name: 'Download original' }).click();
  const original = await download;
  expect(original.suggestedFilename()).toBe('wrong.docx');
  expect((await readFile(await original.path())).equals(buffer)).toBe(true);
});

test('PPTX import retains large reused backgrounds and wrapped text @ui', async ({ page, request }, testInfo) => {
  test.setTimeout(90_000);
  const { upload, headers } = await uploadOffice(page, request, fixture('reused-large-background.pptx'));
  expect(upload.document_id).toBeTruthy();
  expect(upload.diagnostics.map((issue: {message: string}) => issue.message).join(' ')).not.toMatch(/media.*budget|unsupported or missing/i);
  const document = (await (await request.get(`/api/v1/documents/${upload.document_id}`, { headers })).json()).data;
  expect(document.version).toBe(1);
  expect(document.content.metadata.pptx_import_revision).toBe(3);
  expect(document.content.slides).toHaveLength(20);
  expect(Buffer.byteLength(JSON.stringify(document.content))).toBeLessThan(20 * 1024 * 1024);
  for (const slide of document.content.slides) {
    expect(slide.elements.filter((element: any) => element.type === 'Image')).toHaveLength(1);
  }

  await page.getByRole('link', { name: 'reused-large-background.pptx', exact: true }).click();
  await expect(page).toHaveURL(/\/slides\//);
  await page.locator('.slide-canvas').waitFor({ timeout: 30_000 });
  await expect(page.locator('.slide-thumbnail')).toHaveCount(20);
  for (const viewport of [{ width: 1280, height: 720 }, { width: 900, height: 700 }, { width: 390, height: 844 }]) {
    await page.setViewportSize(viewport);
    await expect.poll(() => page.locator('.slide-list').evaluate(list => {
      const cards = [...list.querySelectorAll('.slide-thumbnail')];
      return cards.every((card, index) => {
        const bounds = card.getBoundingClientRect();
        const picture = card.querySelector('img')!.getBoundingClientRect();
        const number = card.querySelector('.slide-thumb-number')!.getBoundingClientRect();
        const next = cards[index + 1]?.getBoundingClientRect();
        return picture.height > 0 && picture.top >= bounds.top && picture.bottom <= bounds.bottom + 1
          && number.right <= picture.left + 1 && (!next || next.top >= bounds.bottom + 8);
      }) && list.scrollHeight > list.clientHeight;
    }), { message: `thumbnail cards contain their previews and scroll at ${viewport.width}px` }).toBe(true);
  }
  await page.setViewportSize({ width: 1280, height: 720 });
  const raster = page.getByRole('img', { name: 'Reusable navy background', exact: true });
  await expect(raster).toBeVisible();
  await expect.poll(() => raster.evaluate((image: HTMLImageElement) => image.complete && image.naturalWidth > 0)).toBe(true);
  const pixels = await raster.evaluate((image: HTMLImageElement) => {
    const canvas = document.createElement('canvas');
    canvas.width = 1;
    canvas.height = 1;
    const context = canvas.getContext('2d')!;
    context.drawImage(image, image.naturalWidth / 2, image.naturalHeight / 2, 1, 1, 0, 0, 1, 1);
    return [...context.getImageData(0, 0, 1, 1).data];
  });
  expect(pixels.slice(0, 3)).toEqual([18, 36, 60]);
  const text = page.locator('.slide-canvas img[alt="TextBox"]');
  await expect(text).toHaveCount(2);
  const titleSource = await text.first().getAttribute('src');
  const bodySource = await text.nth(1).getAttribute('src');
  const titleSvg = Buffer.from(titleSource!.split(',')[1], 'base64').toString();
  const bodySvg = Buffer.from(bodySource!.split(',')[1], 'base64').toString();
  expect(titleSvg).toContain('Reusable background 1');
  expect(titleSvg).toContain('text-align:center');
  expect(bodySvg).toContain('text-align:right');
  expect(bodySvg).toContain('white-space:pre-wrap');
  await expect.poll(() => text.evaluateAll((images: HTMLImageElement[]) => images.every(image => image.complete && image.naturalWidth > 0))).toBe(true);
  await page.screenshot({ path: testInfo.outputPath('pptx-background-and-wrapped-text.png') });

  await page.getByRole('button', { name: /^Slide 20:/ }).click();
  await expect.poll(() => page.locator('.slide-list').evaluate(list => list.scrollTop)).toBeGreaterThan(0);
  await expect(raster).toBeVisible();
  await expect.poll(async () => {
    const source = await text.first().getAttribute('src');
    return Buffer.from(source!.split(',')[1], 'base64').toString();
  }).toContain('Reusable background 20');
  await expect.poll(() => raster.evaluate((image: HTMLImageElement) => image.complete && image.naturalWidth > 0)).toBe(true);
  await page.reload();
  await expect(page.locator('.slide-thumbnail')).toHaveCount(20);
  await expect(raster).toBeVisible();
  const reloaded = (await (await request.get(`/api/v1/documents/${upload.document_id}`, { headers })).json()).data;
  expect(reloaded.version).toBe(1);
  expect(reloaded.content.slides).toEqual(document.content.slides);
});

test('PPTX transition sound loop, removal and stop survive saving @ui', async ({ page, request, browser, browserName }, info) => {
  test.setTimeout(90_000);
  const source = 'transition-sounds.pptx';
  const { upload, headers } = await uploadOffice(page, request, fixture(source));
  const base = '/api/v1/documents/';
  const read = async (id = upload.document_id) => {
    const response = await request.get(base + id, {headers});
    expect(response.ok()).toBeTruthy();
    return (await response.json()).data.content.slides.map((slide:any) => slide.transition);
  };
  const before = await read();
  expect(before[0].sound).toMatchObject({kind:'start', name:'Signal & 检查', looped:true, built_in:false});
  expect(before[0].sound.url).toMatch(/^data:audio\/wav;base64,UklGR/);
  expect(before[1]).toBeNull();
  expect(before[2].sound).toEqual({kind:'stop'});
  expect(before[3].sound).toEqual({...before[0].sound, looped:false});
  await page.getByRole('link', {name:source, exact:true}).click();
  await page.locator('.slide-canvas').waitFor({timeout:30_000});
  const settings = page.getByRole('button', { name:'Transition settings', exact:true });
  await settings.click();
  const loop = page.getByRole('checkbox', { name:'Loop transition sound', exact:true });
  await expect(loop).toBeChecked();
  await loop.click();
  await page.getByRole('textbox', {name:'Auto-advance after (ms)', exact:true}).fill('4500');
  const expected = [{...before[0],sound:before[3].sound,advance_after_ms:4500}, ...before.slice(1)];
  await expect.poll(async () => read()).toEqual(expected);
  await page.reload();
  await settings.click();
  await expect(loop).not.toBeChecked();
  const mimeType = 'application/vnd.openxmlformats-officedocument.presentationml.presentation';
  const name = 'transition-sounds-edited.pptx';
  const response = await request.post(base + upload.document_id + '/export/pptx', {headers});
  expect(response.ok()).toBeTruthy();
  const buffer = await response.body();
  const reopened = await postOffice(request, {headers, multipart:{file:{name,mimeType,buffer}}});
  expect(reopened.status()).toBe(201);
  const id = (await reopened.json()).data.document_id;
  expect(id).toBeTruthy();
  expect(id).not.toBe(upload.document_id);
  expect(await read(id)).toEqual(expected);
  await page.getByRole('button',{name:'Remove transition sound'}).click();
  await expect.poll(async () => (await read())[0].sound).toBeUndefined();
  await page.getByRole('checkbox',{name:'Stop previous sound'}).click();
  await expect.poll(async () => read()).toEqual([{...expected[0],sound:{kind:'stop'}}, ...before.slice(1)]);
  await info.attach(source,{body:await readFile(fixture(source)),contentType:mimeType});
  await info.attach(name,{body:buffer,contentType:mimeType});
  await info.attach('browser-sounds.json',{contentType:'application/json',body:JSON.stringify({
    result:'passed',browser:browserName,browser_version:browser.version(),source,
    reopened:await read(id), after_stop:(await read())[0],
  })});
});

test('PPTX animation targets survive deletion, renumbering and reimport @ui', async ({ page, request, browser, browserName }, info) => {
  test.setTimeout(90_000);
  const name = 'external-rich.pptx';
  const { upload, headers } = await uploadOffice(page, request, fixture(name));
  const readSlide = async (id = upload.document_id) => {
    const response = await request.get('/api/v1/documents/' + id, { headers });
    expect(response.ok()).toBeTruthy();
    return (await response.json()).data.content.slides[0];
  };
  const source = await readSlide();
  const [, shape, picture] = source.elements;
  expect(shape.type).toBe('Shape');
  expect(picture.type).toBe('Image');
  expect(source.animations[0].behaviors[0].target_id).toBe(shape.id);
  await page.getByRole('link', {name, exact:true}).click();
  await page.locator('.slide-canvas').waitFor({ timeout:30_000 });
  const theme = page.getByRole('combobox', { name:'Presentation theme', exact:true });
  await theme.selectOption('midnight');
  await expect(theme).toHaveValue('midnight');
  await page.getByRole('menuitem', { name:'Insert', exact:true }).click();
  await page.getByRole('menuitem', { name:/Shape \/ image \/ chart/ }).click();
  const panel = page.locator('.slide-object-panel');
  await expect(panel).toBeVisible();
  await panel.getByRole('button', { name:'Fade Image 3', exact:true }).click();
  await expect.poll(async () => (await readSlide()).animations.length, {timeout:20_000}).toBe(2);
  await panel.getByRole('button', { name:'Delete Shape 2', exact:true }).click();
  await expect(panel.getByRole('button', { name:'Fade Image 2', exact:true })).toBeVisible();
  await expect.poll(async () => (await readSlide()).animations.length, {timeout:20_000}).toBe(1);
  await page.reload();
  await page.locator('.slide-canvas').waitFor({timeout:30_000});
  await expect(theme).toHaveValue('midnight');
  const saved = await readSlide();
  const expected = structuredClone(source.elements.filter((e:any) => e.id !== shape.id));
  const title = expected[0].content;
  expect(title).toMatchObject([
    {font_family:'Georgia', color:'#336699'}, {font_family:'Georgia', color:'#112233'},
  ]);
  // The first run declares accent1. The second inherits tx1 from defRPr.
  for (const run of title) run.font_family = 'Aptos Display';
  title[0].color = '#38BDF8';
  title[1].color = '#020617';
  expect(saved.elements).toEqual(expected);
  const check = (slide:any) => {
    expect(slide.elements[0].content).toEqual(title);
    expect(slide.elements[1].type).toBe('Image');
    expect(slide.animations).toHaveLength(1);
    expect(slide.animations[0].behaviors).toMatchObject([{target_id:slide.elements[1].id, effect:'Fade'}]);
  };
  check(saved);
  const mimeType = 'application/vnd.openxmlformats-officedocument.presentationml.presentation';
  const roundTrip = async (name:string, sourceId = upload.document_id) => {
    const response = await request.post('/api/v1/documents/' + sourceId + '/export/pptx', {headers});
    expect(response.ok()).toBeTruthy();
    const file = {name, buffer:await response.body(), mimeType};
    await info.attach(name, {body:file.buffer, contentType:mimeType});
    const reopened = await postOffice(request, {headers, multipart:{file}});
    expect(reopened.status()).toBe(201);
    const id = (await reopened.json()).data.document_id;
    expect(id).toBeTruthy();
    expect(id).not.toBe(sourceId);
    return readSlide(id);
  };
  check(await roundTrip('renumbered.pptx'));

  await page.getByRole('menuitem', { name:'Insert', exact:true }).click();
  await page.getByRole('menuitem', { name:/Shape \/ image \/ chart/ }).click();
  const pick = (name:string) => panel.getByRole('checkbox', {name, exact:true}).click();
  await pick('Image 2');
  await pick('Group 3');
  await panel.getByRole('button', {name:'Group selected'}).click();
  await expect.poll(async () => (await readSlide()).elements[1].elements, {timeout:20_000})
    .toEqual(saved.elements.slice(1,3));
  await pick('Group 2');
  await panel.getByRole('button', {name:'Duplicate selected'}).click();
  await expect.poll(async () => (await readSlide()).animations.length, {timeout:20_000}).toBe(2);
  const checkGroups = (slide:any) => {
    const groups = slide.elements.filter((e:any) => e.type === 'Group');
    expect(groups).toHaveLength(2);
    const [a,b] = groups.map((g:any) => g.transform);
    expect(b.frame.x-a.frame.x).toBeCloseTo(24);
    expect(b.frame.y-a.frame.y).toBeCloseTo(24);
    expect(b.child).toEqual(a.child);
    const ids = new Set<string>();
    for (const [i, group] of groups.entries()) {
      const [image, nested] = group.elements;
      expect(image.type).toBe('Image');
      expect(nested.type).toBe('Group');
      for (const item of [group, image, nested, nested.elements[0]]) ids.add(item.id);
      expect(slide.animations[i].behaviors).toMatchObject([{target_id:image.id, effect:'Fade'}]);
    }
    expect(ids.size).toBe(8);
    expect(slide.animations).toHaveLength(2);
  };
  await page.reload();
  await page.locator('.slide-canvas').waitFor({timeout:30_000});
  checkGroups(await readSlide());
  const selectEffect = page.getByRole('combobox', { name:'Transition', exact:true });
  await expect(selectEffect).toHaveValue('fade');
  await page.getByRole('button', { name:'Transition settings', exact:true }).click();
  const duration = page.getByRole('textbox', { name:'Duration (ms)', exact:true });
  await expect(duration).toHaveValue('750');
  await selectEffect.selectOption('cover');
  const direction = page.getByRole('combobox', {name:'Transition direction', exact:true});
  await direction.selectOption('ru');
  await page.getByRole('checkbox', {name:'Advance on click', exact:true}).click();
  await page.getByRole('textbox', {name:'Auto-advance after (ms)', exact:true}).fill('4200');
  await expect.poll(async () => (await readSlide()).transition).toMatchObject({
    effect:{kind:'cover',dir:'ru'},duration_ms:750,advance_after_ms:4200,advance_on_click:false,
  });
  await selectEffect.selectOption('none');
  await expect.poll(async () => (await readSlide()).transition).toMatchObject({
    effect:{kind:'cut',through_black:false}, duration_ms:null, advance_after_ms:4200, advance_on_click:false,
  });
  await selectEffect.selectOption('split');
  await direction.selectOption('in');
  await page.getByRole('combobox', {name:'Split orientation'}).selectOption('vert');
  await duration.fill('1250');
  await page.getByRole('combobox', {name:'Transition speed'}).selectOption('slow');
  const split = {effect:{kind:'split',dir:'in',orient:'vert'}, duration_ms:1250,
    speed:'slow',advance_after_ms:4200,advance_on_click:false};
  await expect.poll(async () => (await readSlide()).transition).toEqual(split);
  await page.reload();
  await page.locator('.slide-canvas').waitFor({timeout:30_000});
  await expect(selectEffect).toHaveValue('split');
  const copy = await roundTrip('group-copy.pptx');
  expect(copy.transition).toEqual(split);
  checkGroups(copy);

  // A duplicate moves by 24 pixels in each axis. Layout offsets stay
  // constant, while both parent-relative destinations stay on the same point.
  for (const parent of [false, true]) {
    const original = parent ? 'motion-parent.pptx' : 'motion-offsets.pptx';
    const motion = {name:original, buffer:await readFile(fixture(original)), mimeType};
    await info.attach(original, {body:motion.buffer, contentType:mimeType});
    const imported = await postOffice(request, {headers, multipart:{file:motion}});
    expect(imported.status()).toBe(201);
    const motionId = (await imported.json()).data.document_id;
    const checkOffsets = (slide:any, count:number, reopened = false) => {
      const ids = slide.elements.filter((e:any) => e.type === 'Shape').map((s:any) => s.id);
      expect(new Set(ids).size).toBe(count);
      expect(slide.animations).toHaveLength(count);
      for (const [i, animation] of slide.animations.entries()) {
        let vectors;
        if (!parent) {
          vectors = {by:{x:15500,y:-29000},from:{x:-3000,y:4000},to:null};
        } else if (!reopened) {
          vectors = {by:{x:-5000,y:10000},from:{x:27000,y:58000},to:{x:52500,y:30000}};
        } else {
          vectors = i === 0
            ? {by:null,from:{x:11375,y:24667},to:{x:36875,y:-3333}}
            : {by:null,from:{x:9500,y:21333},to:{x:35000,y:-6667}};
        }
        expect(animation.behaviors).toMatchObject([{target_id:ids[i], effect:{Motion:{
          origin:parent && !reopened ? 'Parent' : 'Layout', path:null, edit_mode:'Relative',
          relative_angle:2700000, point_types:'Af', vectors, rotation_center:{x:-5000,y:50000},
        }}}]);
      }
    };
    checkOffsets(await readSlide(motionId), 1);
    await page.goto('/files');
    await page.getByRole('link', {name:original, exact:true}).click();
    await page.locator('.slide-canvas').waitFor({timeout:30_000});
    await page.getByRole('menuitem', {name:'Insert', exact:true}).click();
    await page.getByRole('menuitem', {name:/Shape \/ image \/ chart/}).click();
    await pick('Shape 2');
    await panel.getByRole('button', {name:'Duplicate selected'}).click();
    await expect.poll(async () => (await readSlide(motionId)).animations.length, {timeout:20_000}).toBe(2);
    checkOffsets(await readSlide(motionId), 2);
    checkOffsets(await roundTrip(parent ? 'parent-copy.pptx' : 'motion-copy.pptx', motionId), 2, true);
    if (parent) {
      // Reparent both shapes after copying. Their centres differ but the
      // two endpoints in slide coordinates must still coincide.
      const shapes = panel.getByRole('checkbox', {name:/^Shape \d+$/});
      await expect(shapes).toHaveCount(2);
      await shapes.first().click();
      await shapes.last().click();
      await panel.getByRole('button', {name:'Group selected'}).click();
      const grouped = (slide:any) => slide.elements.find((e:any) =>
        e.type === 'Group' && e.elements.length === 2 && e.elements.every((s:any) => s.type === 'Shape'));
      await expect.poll(async () => grouped(await readSlide(motionId)), {timeout:20_000}).toBeTruthy();
      const checkGrouped = (slide:any) => checkOffsets({...slide, elements:grouped(slide).elements}, 2, true);
      checkGrouped(await readSlide(motionId));
      await page.reload();
      await page.locator('.slide-canvas').waitFor({timeout:30_000});
      checkGrouped(await roundTrip('parent-grouped.pptx', motionId));
    }
  }
  await info.attach(name, {body:await readFile(fixture(name)), contentType:mimeType});
  await info.attach('browser-animation.json', {
    body:JSON.stringify({browser:browserName, browser_version:browser.version(), result:'passed'}),
    contentType:'application/json',
  });
});

for (const [stem, note] of [['patterns','Pattern notes'], ['gradients','Gradient notes'], ['tiles','Picture notes'], ['maps','Color notes'], ['formats','Format notes'], ['schemes','Scheme notes']] as const) {
  test('PPTX page identity keeps '+stem+' through notes, PDF and reimport @ui', async ({page, request, browser, browserName}, info) => {
    test.setTimeout(100_000);
    const name = stem+'.pptx';
    const {upload, headers} = await uploadOffice(page, request, fixture(name));
    const url = '/api/v1/documents/' + upload.document_id;
    const read = async (id = upload.document_id) => {
      const response = await request.get('/api/v1/documents/' + id, {headers});
      expect(response.ok()).toBeTruthy();
      return (await response.json()).data.content;
    };
    const backgrounds = (deck:any) => [
      ...deck.masters.flatMap((master:any) => [master.background, ...master.layouts.map((l:any) => l.background)]),
      ...deck.slides.map((slide:any) => slide.background),
      ...deck.masters.flatMap((m:any) => [m.color_map,...m.layouts.map((l:any) => l.color_map)]),
      ...deck.slides.map((s:any) => s.color_map),
    ];
    const before = backgrounds(await read());
    const checkTheme = (deck:any) => {
      if (stem !== 'schemes') return;
      expect(deck.theme.accent_colors[0]).toBe('#38BDF8');
      const elements = deck.slides[0].elements;
      expect(elements[7].cells[0].content[0].color).toBe('#F0AE04');
    };
    await page.getByRole('link', {name, exact:true}).click();
    await page.locator('.slide-canvas').waitFor({timeout:30_000});
    if (stem === 'schemes') {
      await page.getByRole('combobox', {name:'Presentation theme', exact:true}).selectOption('midnight');
      await expect.poll(async () => (await read()).theme.name).toBe('Midnight');
    }
    await page.getByRole('button', {name:'Content', exact:true}).click();
    await page.getByRole('textbox', {name:'Speaker notes', exact:true}).fill(note);
    await expect.poll(async () => (await read()).slides[0].notes, {timeout:20_000}).toBe(note);
    await page.reload();
    checkTheme(await read());
    expect(backgrounds(await read())).toEqual(before);
    const python = process.platform === 'win32' ? 'python' : 'python3';
    const check = resolve(__dirname, '../../crates/export/tests/background_cases.py');
    const points: number[][][] = JSON.parse(execFileSync(python, ['-B',check,stem]).toString());
    const thumbs = page.getByRole('img', {name:'Slide thumbnail', exact:true});
    await expect(thumbs).toHaveCount(points.length, {timeout:30_000});
    const canvas = await thumbs.evaluateAll(async (images, points) => {
      const ctx = document.createElement('canvas').getContext('2d')!;
      return Promise.all(images.map(async (image, i) => {
        const img = image as HTMLImageElement;
        await img.decode();
        return points[i].map(([x,y]) => {
          ctx.drawImage(img,x,y,1,1,0,0,1,1);
          return [...ctx.getImageData(0,0,1,1).data].slice(0,3);
        });
      }));
    }, points);
    const save = async (kind:string, contentType:string) => {
      const response = await request.post(url+'/export/'+kind, {headers,timeout:60_000});
      expect(response.status()).toBe(200);
      const buffer = await response.body();
      const name = stem+'-edited.'+kind;
      await writeFile(info.outputPath(name), buffer);
      await info.attach(name, {body:buffer,contentType});
      return {name,mimeType:contentType,buffer};
    };
    const file = await save('pptx','application/vnd.openxmlformats-officedocument.presentationml.presentation');
    const pdf = await save('pdf','application/pdf');
    execFileSync(python, ['-B',check,stem,info.outputPath(file.name),info.outputPath(pdf.name)], {input:JSON.stringify(canvas)});
    const result = await postOffice(request, {headers, multipart:{file}});
    expect(result.status()).toBe(201);
    const id = (await result.json()).data.document_id;
    expect(id).toBeTruthy();
    expect(id).not.toBe(upload.document_id);
    const after = await read(id);
    expect(after.slides[0].notes).toBe(note);
    checkTheme(after);
    expect(backgrounds(after)).toEqual(before);
    await info.attach('browser-'+stem+'.json', {
      body: JSON.stringify({browser:browserName,browser_version:browser.version(),result:'passed',canvas}),
      contentType:'application/json',
    });
  });
}

test('PPTX page identity retains local text defaults across a notes edit @ui', async ({page, request, browser, browserName}, info) => {
  test.setTimeout(90_000);
  const name = 'render-audit.pptx';
  const {upload, headers} = await uploadOffice(page, request, fixture(name));
  const readSlides = async (id:string) => {
    const response = await request.get('/api/v1/documents/' + id, {headers});
    expect(response.ok()).toBeTruthy();
    return (await response.json()).data.content.slides;
  };
  const load = async () => (await readSlides(upload.document_id))[0];
  const original = await load();
  const boxes = original.elements.filter((e:any) => e.type === 'TextBox');
  expect(boxes[0].text_levels['0']).toMatchObject({font_family:'Microsoft YaHei', font_size:30, bold:true});
  expect(boxes[2].text_levels['0']).toMatchObject({alignment:'center', font_size:22.5});
  await page.getByRole('link', {name, exact:true}).click();
  const openNotes = async () => {
    await page.locator('.slide-canvas').waitFor({timeout:30_000});
    await page.getByRole('button', {name:'Content', exact:true}).click();
    return page.getByRole('textbox', {name:'Speaker notes', exact:true});
  };
  const marker = '页内文字样式 — local text defaults';
  await (await openNotes()).fill(marker);
  await expect.poll(async () => (await load()).notes, {timeout:20_000}).toBe(marker);
  await page.reload();
  await expect(await openNotes()).toHaveValue(marker);
  const saved = await load();
  expect(saved.elements).toEqual(original.elements);
  const response = await request.post('/api/v1/documents/' + upload.document_id + '/export/pptx', {headers});
  expect(response.ok()).toBeTruthy();
  const file = {
    name:'render-audit-edited.pptx',
    mimeType:'application/vnd.openxmlformats-officedocument.presentationml.presentation',
    buffer:await response.body(),
  };
  const reopened = await postOffice(request, {headers, multipart:{file}});
  expect(reopened.status()).toBe(201);
  const id = (await reopened.json()).data.document_id;
  expect(id).toBeTruthy();
  expect(id).not.toBe(upload.document_id);
  const copy = await readSlides(id);
  expect(copy[0].notes).toBe(marker);
  const declarations = (slides:any[]) => slides.map(slide => slide.elements
    .filter((e:any) => e.type === 'TextBox' && !e.placeholder)
    .map((e:any) => ({levels:e.text_levels, runs:e.content.map((r:any) => ({text:r.text, source:r.source}))})));
  const after = declarations(copy);
  expect(after.map(boxes => boxes.length)).toEqual([4,2,2,3]);
  expect(after).toEqual(declarations(await readSlides(upload.document_id)));
  await info.attach(file.name, {body:file.buffer, contentType:file.mimeType});
  await info.attach('browser-local-text.json', {
    body: JSON.stringify({browser:browserName, browser_version:browser.version(), result:'passed',
      levels:after[0].map((box:any) => box.levels), counts:after.map(boxes => boxes.length)}),
    contentType:'application/json',
  });
});

for (const [layout, width, height] of [['standard', 960, 720], ['portrait', 720, 960]] as const) {
  test(`PPTX page identity and inherited slots survive moving and copying (${layout}) @ui`, async ({ page, request, browserName, browser }, testInfo) => {
    test.setTimeout(90_000);
    const prefix = `pages-${layout}`;
    const name = prefix + '.pptx';
    const saved = prefix + '-saved.pptx';
    const { upload, headers } = await uploadOffice(page, request, fixture(name));
    const url = '/api/v1/documents/' + upload.document_id;
    const load = async (path = url) => {
      const response = await request.get(path, { headers });
      expect(response.ok()).toBeTruthy();
      return (await response.json()).data.content;
    };
    const source = await load();
    const exportBytes = async () => {
      const response = await request.post(url + '/export/pptx', { headers });
      expect(response.ok()).toBeTruthy();
      return response.body();
    };
    await writeFile(testInfo.outputPath(name), await readFile(fixture(name)));
    await writeFile(testInfo.outputPath(saved), await exportBytes());
    expect(source.metadata).toMatchObject({ slide_width: width, slide_height: height });
    expect(source.slides.map((s: any) => s.pptx_id)).toEqual([913, 280]);
    const sections = [
      {name:'Main', slide_count:1, id:'2d997534-ba17-4056-9338-9f399be79a87'},
      {name:'Q&A', slide_count:0, id:'5917e92e-da28-44d0-b8c0-955d11094fbe'},
      {name:'Details', slide_count:1, id:'53637d31-26d0-4c22-9897-9ae505de125f'},
    ];
    expect(source.sections).toEqual(sections);
    expect(source.slides.map((s: any) => s.notes)).toEqual(['Alpha notes\nSecond line', 'Beta notes\nSecond line']);
    await page.getByRole('link', { name, exact: true }).click();
    await page.locator('.slide-canvas').waitFor({ timeout: 30_000 });
    const cards = page.locator('.slide-thumbnail');
    await expect(cards).toHaveCount(2);
    await expect(cards.nth(0)).toContainText('Alpha');
    await expect(cards.nth(1)).toContainText('Beta');
    const background = page.getByRole('textbox', {name:'Background color', exact:true});
    const expectedAlpha = structuredClone(source.slides[0]);
    const expectedBeta = structuredClone(source.slides[1]);
    expect(source.slides.map((s:any) => s.background)).toEqual([undefined,undefined]);
    await expect(background).toHaveValue('#FCFAF2');
    const selectLayout = page.getByRole('combobox', {name:'Slide layout', exact:true});
    if (layout === 'portrait') {
      expect(source.masters.map((m:any) => m.layouts.map((l:any) => l.id))).toEqual([[2147483649,2147483650],[2147483665,2147483666]]);
      await expect(selectLayout).toHaveValue('2147483649');
      await selectLayout.selectOption('2147483665');
      await expect.poll(async () => (await load()).slides[0].elements[0].x).toBe(125);
      await expect(background).toHaveValue('#E0EFFA');
      await selectLayout.selectOption('2147483649');
      await expect.poll(async () => (await load()).slides[0]).toEqual(source.slides[0]);
      // Explicit color, even when equal, must shield the page from subsequent master edits.
      await background.fill('#112233');
      await background.fill('#FCFAF2');
      await expect.poll(async () => (await load()).slides[0].background).toEqual({Solid:'#FCFAF2'});
      await page.getByRole('button', {name:'Edit master',exact:true}).click();
      const masterColor = page.getByRole('textbox',{name:'Master background color'});
      await masterColor.fill('invalid');
      await page.getByRole('button',{name:'Apply master color'}).click();
      await expect(page.getByText(/Enter six hex digits/)).toBeVisible();
      await masterColor.fill('#DAF3DA');
      await page.getByRole('button',{name:'Apply master color'}).click();
      await expect.poll(async () => (await load()).masters[0].background).toEqual({Solid:'#DAF3DA'});
      await expect(background).toHaveValue('#FCFAF2');
      await page.getByRole('button',{name:'Use inherited background'}).click();
      await expect(background).toHaveValue('#DAF3DA');
      const x = page.getByRole('textbox',{name:'Master title X', exact:true});
      await expect(x).toHaveValue('70');
      await x.fill('90');
      await page.getByRole('button',{name:'Apply title position'}).click();
      expectedAlpha.elements[0].x = 90;
      const style = page.getByRole('combobox', {name:'Master text style', exact:true});
      const size = page.getByRole('textbox', {name:'Master font size', exact:true});
      const color = page.getByRole('textbox', {name:'Master text color', exact:true});
      const apply = page.getByRole('button', {name:'Apply master text style', exact:true});
      await style.selectOption('title-1');
      await expect(size).toHaveValue('30');
      await expect(color).toHaveValue('accent1');
      const direction = page.getByRole('combobox',{name:'Master paragraph direction',exact:true});
      await expect(direction).toHaveValue('inherit');
      await direction.selectOption('true');
      await apply.click();
      await expect.poll(async () => (await load()).slides[0].elements[0].content[0].paragraph.rtl).toBe(true);
      await expect(direction).toHaveValue('true');
      await direction.selectOption('inherit');
      await size.fill('42');
      await color.fill('#1E7145');
      await apply.click();
      expectedAlpha.elements[0].content[0].color = '#1E7145';
      await expect.poll(async () => (await load()).slides[0]).toEqual(expectedAlpha);
      await expect(size).toHaveValue('42');
      await style.selectOption('body-2');
      await expect(size).toHaveValue('17');
      await size.fill('21');
      await apply.click();
      expectedBeta.elements[1].content[0].font_size = 21;
      await expect.poll(async () => (await load()).slides[1]).toEqual(expectedBeta);
      await page.getByRole('textbox',{name:'Master Shape 1 X', exact:true}).fill('80');
      await page.getByRole('button',{name:'Apply Master Shape 1 position'}).click();
      await expect.poll(async () => (await load()).masters[0].decorations[0].x).toBe(80);
      await expect.poll(async () => (await load()).slides[0]).toEqual(expectedAlpha);
      await page.getByRole('button', {name:'Close master',exact:true}).click();
    }
    const edit = async (action: string) => {
      await page.getByRole('menuitem', { name: 'Edit', exact: true }).click({ timeout: 10_000 });
      await page.getByRole('menuitem', { name: action, exact: true }).click({ timeout: 10_000 });
    };
    const headings = page.locator('.slide-section-name');
    await expect(headings).toHaveText(['Main', 'Details']);
    await edit('Move slide down');
    await expect(headings).toHaveText(['Details', '']);
    await expect(cards.nth(0)).toContainText('Beta');
    await cards.nth(0).click();
    if (layout === 'portrait') {
      await page.getByRole('button',{name:'Edit master',exact:true}).click();
      const member = 'Layout Group 2 / Group 1 / Shape 1';
      await page.getByRole('combobox',{name:'Template drawing',exact:true}).selectOption({label:member});
      const x = page.getByRole('textbox',{name:member+' X',exact:true});
      await expect(x).toHaveValue('10');
      await x.fill('30');
      await page.getByRole('button',{name:'Apply '+member+' position',exact:true}).click();
      const expected = structuredClone(source.masters[0].layouts[1]);
      expected.decorations[1].elements[0].elements[0].x = 30;
      const layoutData = async () => (await load()).masters[0].layouts[1];
      await expect.poll(layoutData).toEqual(expected);
      await expect(x).toHaveValue('30');
      await page.getByRole('button',{name:'Close master',exact:true}).click();
      await edit('Undo');
      await expect.poll(layoutData).toEqual(source.masters[0].layouts[1]);
      await edit('Redo');
      await expect.poll(layoutData).toEqual(expected);
    }
    await edit('Duplicate slide');
    await expect(cards).toHaveCount(3);
    if (layout === 'portrait') {
      await expect(selectLayout).toHaveValue('2147483650');
      await selectLayout.selectOption('2147483665');
      await expect.poll(async () => (await load()).slides[1].layout_id).toBe(2147483665);
      await expect(background).toHaveValue('#E0EFFA');
      await background.fill('#FDF0CE');
      await expect.poll(async () => (await load()).slides[1].background).toEqual({Solid:'#FDF0CE'});
    }
    await expect(page.getByRole('textbox', {name:'Section 2 name'})).toHaveValue('Q&A');
    sections[0].slide_count = 0;
    sections[2].slide_count = 3;
    sections[2].name = 'Details & "Q2"';
    await page.getByRole('textbox', {name:'Section 3 name'}).fill(sections[2].name);
    await expect(headings).toHaveText([sections[2].name, '', '']);
    await expect.poll(async () => (await load()).sections).toEqual(sections);
    await page.getByRole('button', { name: 'Content', exact: true }).click();
    await expect(page.getByRole('textbox', { name: 'Speaker notes' })).toHaveValue('Beta notes\nSecond line');
    await page.getByRole('textbox', { name: 'Slide title', exact: true }).fill('Copy');
    const titles = (slides: any[]) => slides.map(s => s.elements[0].content.map((r: any) => r.text).join(''));
    await expect.poll(async () => titles((await load()).slides), { timeout: 30_000 }).toEqual(['Beta', 'Copy', 'Alpha']);
    const { slides } = await load();
    expect(slides[0]).toEqual(expectedBeta);
    expect(slides[1].elements[1].content[0].font_size).toBe(17);
    expect(slides[2]).toEqual(expectedAlpha);
    expect(new Set(slides.map((s: any) => s.id)).size).toBe(3);
    expect(slides[1].pptx_id).toBeUndefined();
    expect(slides[1].elements[0].x).toBe(110);
    expect(slides[1].notes).toBe(source.slides[1].notes);
    expect(slides[1].elements[1]).toEqual(source.slides[1].elements[1]);
    expect(slides[1].elements[0].placeholder).toEqual({ index: 0, kind: 'title' });
    const file = {
      name: prefix + '-edited.pptx',
      mimeType: 'application/vnd.openxmlformats-officedocument.presentationml.presentation',
      buffer: await exportBytes(),
    };
    await writeFile(testInfo.outputPath(file.name), file.buffer);
    for (const part of [name, saved, file.name]) {
      await testInfo.attach(part, { body: await readFile(testInfo.outputPath(part)), contentType: file.mimeType });
    }
    const python = process.platform === 'win32' ? 'python' : 'python3';
    const verifier = resolve(__dirname, '../../crates/export/tests/verify_office_readers.py');
    execFileSync(python, [verifier, testInfo.outputDir, '--browser-pages', layout]);
    const evidence = JSON.parse(await readFile(testInfo.outputPath('browser-pages.json'), 'utf8'));
    expect(evidence.result).toBe('passed');
    await testInfo.attach('browser-pages.json', {
      body: JSON.stringify({ ...evidence, browser: browserName, browser_version: browser.version() }), contentType: 'application/json',
    });
    const reopened = await postOffice(request, { headers, multipart: { file } });
    expect(reopened.status()).toBe(201);
    const { document_id } = (await reopened.json()).data;
    expect(document_id).toBeTruthy();
    expect(document_id).not.toBe(upload.document_id);
    const copy = await load('/api/v1/documents/' + document_id);
    expect(copy.metadata).toMatchObject({ slide_width: width, slide_height: height });
    expect(titles(copy.slides)).toEqual(['Beta', 'Copy', 'Alpha']);
    expect(copy.sections).toEqual(sections);
    expect(copy.masters[0].background.Solid).toBe(layout === 'portrait' ? '#DAF3DA' : '#FCFAF2');
    expect(copy.slides.map((s:any) => s.background)).toEqual(slides.map((s:any) => s.background));
    expect(copy.slides[2].elements[0].content[0]).toMatchObject({
      color: expectedAlpha.elements[0].content[0].color, font_size: 36, bold: true,
    });
    expect(copy.slides[0].elements[1].content[0].font_size).toBe(expectedBeta.elements[1].content[0].font_size);
    expect(copy.slides[1].elements[1].content[0].font_size).toBe(17);
    expect(copy.slides[2].elements[0].x).toBe(expectedAlpha.elements[0].x);
    if (layout === 'portrait') {
      expect(copy.masters[0].decorations).toMatchObject([{x:80,fill_color:'#127DA8'}]);
      expect(copy.masters[0].layouts[1].decorations).toMatchObject([
        {x:120,fill_color:'#CD653B'},
        {type:'Group',transform:{flip:{horizontal:true}},elements:[
          {type:'Group',transform:{rotation:90},elements:[{x:30,fill_color:'#25934E'},{x:40,fill_color:'#7139BB'}]},
        ]},
      ]);
      expect(copy.masters[1].layouts[1].hide_master_shapes).toBe(true);
      expect(copy.slides.map((s:any)=>s.elements.length)).toEqual([2,2,1]);
    }
    const ids = copy.slides.map((s: any) => s.pptx_id);
    expect(ids).toEqual([280, expect.any(Number), 913]);
    expect(new Set(ids).size).toBe(3);
    expect(copy.slides.map((s: any) => s.notes)).toEqual(slides.map((s: any) => s.notes));
    expect(copy.slides[1].elements[1].placeholder.index).toBe(7);
    expect(copy.slides[1].elements[0].content[0]).toMatchObject({ font_family: 'Georgia', font_size: 24 });
    await page.reload();
    await page.locator('.slide-canvas').waitFor({ timeout: 30_000 });
    await expect(cards).toHaveCount(3);
    await expect(cards.nth(1)).toContainText('Copy');
    await expect(headings).toHaveText([sections[2].name, '', '']);
  });
}

for (const [kind, prefix, title] of [
  ['geometry', 'nested-geometry', 'nested geometry'],
  ['bands', 'merged-bands', 'fully merged row'],
  ['media', 'media-turns', 'video poster and reflected charts'],
  ['paint', 'paint-limits', 'picture alpha and overflow'],
] as const) {
  test(`PPTX ${title} survives editing in the canvas, thumbnail, PDF and export @ui`,
    async ({ page, request, browserName, browser }, testInfo) => {
      test.setTimeout(120_000);
      await page.setViewportSize({ width: 1700, height: 1100 });
      const file = prefix + '.pptx';
      const { upload, headers } = await uploadOffice(page, request, fixture(file));
      expect(upload.document_id).toBeTruthy();
      const url = '/api/v1/documents/' + upload.document_id;
      const source = (await (await request.get(url, { headers })).json()).data;
      const elements = source.content.slides[0].elements;
      if (kind === 'media') {
        expect(elements.map((e: any) => e.type)).toEqual(['Video', 'Group', 'Chart', 'Chart']);
        expect(elements[0].poster).toMatch(/^data:image\/png;base64,/);
        expect(elements[0].url).toMatch(/^data:video\/mp4;base64,/);
        expect(elements[0].rotation).toBe(90);
        expect(elements[2].data.datasets[0].values).toEqual([1, 6]);
      } else if (kind === 'paint') {
        expect(elements.slice(0, 4).map((e: any) => e.alpha_modifiers ?? []))
          .toEqual([[], [50000], [0], [200000, 50000]]);
        expect(new Set(elements.slice(0, 4).map((e: any) => e.url)).size).toBe(1);
        expect(elements[4].text_layout.clip_horizontal).toBe(true);
        expect(elements[6].text_layout.vertical_overflow).toBe('clip');
        expect(elements.slice(8).map((e:any) => e.text_layout.vertical_overflow)).toEqual(Array(4).fill('ellipsis'));
      } else {
        expect(elements[1].fill_color).toBe('rgba(112,48,160,0.50000)');
        const group = elements[0];
        const table = elements[3];
        expect(table.type).toBe('Table');
        expect(table.cells).toHaveLength(kind === 'bands' ? 4 : 11);
        if (kind === 'bands') {
          expect(table.row_heights).toEqual([50, 70, 60]);
          expect(table.column_widths).toEqual([160, 260, 180]);
        }
        expect(table.cells.filter((cell: any) => cell.row_span > 1 || cell.column_span > 1)
          .map((cell: any) => [cell.row, cell.column, cell.row_span, cell.column_span]))
          .toEqual([[0, 0, 2, 2], [0, 2, 2, 1], [2, 0, 1, 2]]);
        expect(group.transform.frame).toEqual({ x: 160, y: 80, width: 480, height: 360 });
        expect(group.elements[0].elements[1].flip.horizontal).toBe(true);
      }
      const save = async (name: string, data: Buffer) => {
        await writeFile(testInfo.outputPath(name), data);
        await testInfo.attach(name, { body: data, contentType: name.endsWith('.png') ? 'image/png' :
          name.endsWith('.pdf') ? 'application/pdf' : 'application/vnd.openxmlformats-officedocument.presentationml.presentation' });
      };
      await save(file, await readFile(fixture(file)));
      await page.getByRole('link', { name: file, exact: true }).click();
      const canvas = page.locator('.slide-canvas');
      const thumbnail = page.getByRole('img', { name: 'Slide thumbnail', exact: true });
      for (const edited of [false, true]) {
        const name = edited ? prefix + '-edited' : prefix;
        if (edited) {
          if (kind === 'media') {
            const vertical = { horizontal: false, vertical: true };
            elements[0].flip = elements[1].transform.flip = elements[2].flip = vertical;
            elements[3].data.presentation.title = 'Updated';
          } else if (kind === 'paint') {
            elements[1].alpha_modifiers = [25000];
            elements[4].text_layout.clip_horizontal = false;
            elements[7].text_layout.vertical_overflow = 'clip';
            for (const box of elements.slice(8,11)) box.height = 136;
          } else if (kind === 'bands') {
            elements[3].row_heights = [50, 40, 90];
            elements[3].column_widths = [160, 200, 240];
          } else {
            elements[0].transform.frame.x += 60;
          }
          const saved = await request.put(url, {
            headers, data: { content: source.content, expected_version: source.version },
          });
          expect(saved.status(), await saved.text()).toBe(200);
          await page.reload();
        }
        await expect(canvas).toBeVisible({ timeout: 30_000 });
        const widths = kind === 'paint' ? [96, ...Array(12).fill(960)] : Array(5).fill(960);
        await expect(canvas.locator('img')).toHaveCount(widths.length);
        if (kind === 'geometry' || kind === 'bands') {
          await expect(canvas.getByRole('img', { name: 'Group', exact: true })).toHaveCount(2);
        }
        await expect.poll(() => canvas.locator('img').evaluateAll((images: HTMLImageElement[]) =>
          images.map(image => image.complete ? image.naturalWidth : 0).sort((a, b) => a - b)))
          .toEqual(widths);
        await save(name + '-canvas.png', await canvas.screenshot());
        // Inspect the image delivered to the thumbnail at its native size.
        await thumbnail.evaluate(async (image: HTMLImageElement) => {
          await image.decode();
          const enlarged = image.cloneNode() as HTMLImageElement;
          enlarged.id = 'thumbnail-inspection';
          enlarged.style.cssText = 'position:fixed;left:0;top:0;width:960px;height:720px;z-index:99999';
          document.body.append(enlarged);
          await enlarged.decode();
        });
        const preview = page.locator('#thumbnail-inspection');
        await save(name + '-thumbnail.png', await preview.screenshot());
        await preview.evaluate(node => node.remove());
        for (const extension of ['pptx', 'pdf']) {
          const response = await request.post(url + '/export/' + extension, { headers, timeout: 60_000 });
          expect(response.status()).toBe(200);
          const suffix = !edited && extension === 'pptx' ? '-saved' : '';
          const filename = name + suffix + '.' + extension;
          const buffer = await response.body();
          await save(filename, buffer);
          if (kind === 'bands' && extension === 'pptx') {
            const upload = await postOffice(request, { headers, multipart: {
              file: { name: filename, buffer, mimeType: 'application/vnd.openxmlformats-officedocument.presentationml.presentation' },
            } });
            expect(upload.status()).toBe(201);
            const id = (await upload.json()).data.document_id;
            const copy = await request.get('/api/v1/documents/' + id, { headers });
            const table = (await copy.json()).data.content.slides[0].elements[3];
            expect(table).toMatchObject({ x: 120, y: 480, width: 600, height: 180,
              row_heights: elements[3].row_heights, column_widths: elements[3].column_widths });
            expect(table.cells.map((c: any) => [c.row, c.column, c.content[0].text]))
              .toEqual([[0, 0, 'Merged'], [0, 2, 'Tall'], [2, 0, 'Wide'], [2, 2, 'End']]);
          }
        }
      }
      const python = process.platform === 'win32' ? 'python' : 'python3';
      const verifier = resolve(__dirname, `../../crates/export/tests/${kind === 'bands' ? 'geometry' : kind}_cases.py`);
      if (kind === 'media') {
        execFileSync(python, [verifier, testInfo.outputDir, 'edit-workbook']);
        const name = 'worksheet-edited.pptx';
        const buffer = await readFile(testInfo.outputPath(name));
        await save(name, buffer);
        const post = await postOffice(request, { headers, multipart: {
          file: { name, buffer, mimeType: 'application/vnd.openxmlformats-officedocument.presentationml.presentation' },
        } });
        expect(post.status(), await post.text()).toBe(201);
        const reopened = (await post.json()).data;
        expect(reopened.document_id).toBeTruthy();
        const endpoint = '/api/v1/documents/' + reopened.document_id;
        const doc = (await (await request.get(endpoint, { headers })).json()).data.content;
        const charts = doc.slides[0].elements.slice(2);
        expect(charts[0].data.labels).toEqual(['East', 'West']);
        expect(charts[0].data.datasets[0]).toMatchObject({ name: 'Net & tax', values: [3.5, -18] });
        expect(charts[1].data.datasets[0]).toMatchObject({ name: 'Sales', values: [1, 6] });
        expect(doc.metadata.import_warnings.join(' ')).toContain('differs from its chart cache');
        const response = await request.post(endpoint + '/export/pptx', { headers });
        expect(response.status(), await response.text()).toBe(200);
        await save('chart-refreshed.pptx', await response.body());
      }
      const result = JSON.parse(execFileSync(python, [verifier, testInfo.outputDir, kind === 'bands' ? 'bands' : 'browser'], { encoding: 'utf8' }));
      expect(result.result).toBe('passed');
      await testInfo.attach(`browser-${kind}.json`, {
        body: JSON.stringify({ ...result, browser: browserName, browser_version: browser.version() }),
        contentType: 'application/json',
      });
    });
}

test('PPTX plots separate scatter coordinates on the slide and thumbnail @ui', async ({request,page,browser,browserName},info) => {
  test.setTimeout(120_000);
  const source = 'scatter-axes.pptx';
  const proof = scatterProof(info,browserName,browser.version(),source);
  const {upload,headers} = await uploadOffice(page,request,fixture(source));
  await page.getByRole('link',{name:source,exact:true}).click();
  await proof.capture(page.locator('.slide-canvas img[alt="Chart"]'),'slide');
  await proof.capture(page.getByRole('img',{name:'Slide thumbnail',exact:true}),'thumbnail');
  const response = await request.post('/api/v1/documents/'+upload.document_id+'/export/pdf',{headers,timeout:60_000});
  expect(response.status()).toBe(200);
  await proof.finish(await response.body());
});

test('PPTX embedded formulas refresh after a source-only edit @ui', async ({request,page,browser,browserName},info) => {
  test.setTimeout(120_000);
  const name = 'embedded-formulas.pptx';
  const {upload, headers} = await uploadOffice(page,request,fixture(name));
  const mimeType = 'application/vnd.openxmlformats-officedocument.presentationml.presentation';
  const verifier = resolve(__dirname, '../../crates/export/tests/embedded_cases.py');
  const python = process.platform === 'win32' ? 'python' : 'python3';
  const save = async (file: string, body: Buffer) => {
    await writeFile(info.outputPath(file),body);
    await info.attach(file,{body,contentType:file.endsWith('.svg') ? 'image/svg+xml' : mimeType});
  };
  await save(name, await readFile(fixture(name)));
  let id = upload.document_id;
  for (const stage of ['saved','edited']) {
    const edited = stage === 'edited';
    if (edited) {
      execFileSync(python,[verifier,info.outputDir,'edit']);
      const buffer = await readFile(info.outputPath('changed.pptx'));
      await save('changed.pptx',buffer);
      const response = await postOffice(request, {headers,multipart:{
        file:{name:'changed.pptx',buffer,mimeType},
      }});
      expect(response.status()).toBe(201);
      id = (await response.json()).data.document_id;
      expect(id).toBeTruthy();
      expect(id).not.toBe(upload.document_id);
      await page.goto('/files');
    }
    const endpoint = '/api/v1/documents/'+id;
    const doc = (await (await request.get(endpoint,{headers})).json()).data.content;
    expect(doc.metadata.import_warnings.join(' ')).toContain('differs from its chart cache');
    const chart = doc.slides[0].elements[0];
    expect(chart.workbook.book.sheets).toHaveLength(2);
    expect(chart.data.datasets[0]).toMatchObject({name:edited ? 'Adjusted net' : 'Net sales',values:edited ? [9,21,12] : [6,14,8]});
    await page.getByRole('link',{name:edited ? 'changed.pptx' : name,exact:true}).click();
    const image = page.locator('.slide-canvas img[alt="Chart"]');
    await expect(image).toBeVisible();
    const svg = Buffer.from((await image.getAttribute('src'))!.split(',')[1],'base64');
    expect(svg.toString()).toContain(edited ? 'Central' : 'East');
    await save(stage+'.svg',svg);
    const response = await request.post(endpoint+'/export/pptx',{headers});
    expect(response.status()).toBe(200);
    await save(stage+'.pptx',await response.body());
  }
  execFileSync(python,[verifier,info.outputDir,'check']);
  await info.attach('browser-embedded.json',{contentType:'application/json',body:Buffer.from(JSON.stringify({
    browser:browserName, browser_version:browser.version(), result:'passed',
  }))});
});

test('PPTX data labels retain sign, position and source format on reversed bars @ui', async ({request,page,browser,browserName},info) => {
  test.setTimeout(120_000);
  const name = 'label-positions.pptx';
  const {upload,headers} = await uploadOffice(page,request,fixture(name));
  const url = '/api/v1/documents/'+upload.document_id;
  const doc = (await (await request.get(url,{headers})).json()).data;
  const save = async (file: string, body: Buffer) => {
    const contentType = file.endsWith('.svg') ? 'image/svg+xml' : file.endsWith('.pdf') ? 'application/pdf' :
      'application/vnd.openxmlformats-officedocument.presentationml.presentation';
    await writeFile(info.outputPath(file),body);
    await info.attach(file,{body,contentType});
  };
  await save(name,await readFile(fixture(name)));
  await page.getByRole('link',{name,exact:true}).click();
  for (const stage of ['saved','edited']) {
    if (stage==='edited') {
      const style = doc.content.slides[0].elements[0].data.presentation;
      style.horizontal = true;
      style.value_axis.reversed = true;
      style.labels.defaults.position = 'inEnd';
      const changed = await request.put(url,{headers,data:{content:doc.content,expected_version:doc.version}});
      expect(changed.status(),await changed.text()).toBe(200);
      await page.reload();
    }
    const image = page.locator('.slide-canvas img[alt="Chart"]');
    await expect(image).toBeVisible({timeout:30_000});
    await image.evaluate((img:HTMLImageElement) => img.decode());
    await save(stage+'.svg',Buffer.from((await image.getAttribute('src'))!.split(',')[1],'base64'));
    for (const kind of ['pptx','pdf']) {
      const response = await request.post(url+'/export/'+kind,{headers,timeout:60_000});
      expect(response.status()).toBe(200);
      await save(stage+'.'+kind,await response.body());
    }
  }
  const python = process.platform === 'win32' ? 'python' : 'python3';
  execFileSync(python,[resolve(__dirname,'../../crates/export/tests/label_cases.py'),info.outputDir]);
  await info.attach('browser-labels.json',{contentType:'application/json',body:Buffer.from(JSON.stringify({
    browser:browserName,browser_version:browser.version(),result:'passed',
  }))});
});

test('PPTX page identity includes inherited backgrounds in the canvas and printed PDF @ui', async ({page,request}, info) => {
  test.setTimeout(100_000);
  const name = 'pages-portrait.pptx';
  const {upload,headers} = await uploadOffice(page,request,fixture(name));
  await page.getByRole('link',{name,exact:true}).click();
  const preview = page.getByRole('img',{name:'Slide preview',exact:true});
  const thumbnails = page.getByRole('img',{name:'Slide thumbnail',exact:true});
  const pixel = (image: typeof preview, x=4, y=4) => image.evaluate((img: HTMLImageElement, [x,y]) => {
    // A redraw can replace src while decode() is pending. Sample only a loaded frame.
    if (!img.complete || !img.naturalWidth) return null;
    const canvas = document.createElement('canvas');
    const ctx = canvas.getContext('2d')!;
    ctx.drawImage(img, x,y,1,1,0,0,1,1);
    return [...ctx.getImageData(0,0,1,1).data];
  },[x,y]);
  await expect(preview).toBeVisible({timeout:30_000});
  await expect.poll(() => pixel(preview)).toEqual([252,250,242,255]);
  await page.getByRole('button',{name:'Edit master', exact:true}).click();
  await page.getByRole('textbox',{name:'Master background color'}).fill('#2874B2');
  await page.getByRole('button',{name:'Apply master color'}).click();
  const url = '/api/v1/documents/' + upload.document_id;
  await expect.poll(async () => (await (await request.get(url,{headers})).json()).data.content.masters[0].background)
    .toEqual({Solid:'#2874B2'});
  await expect.poll(() => pixel(preview)).toEqual([40,116,178,255]);
  await expect.poll(() => pixel(thumbnails.first())).toEqual([40,116,178,255]);
  await expect.poll(() => pixel(thumbnails.last())).toEqual([224,239,250,255]);
  const master = [18,125,168,255], layout = [205,101,59,255];
  await expect.poll(() => pixel(preview,160,640)).toEqual(master);
  await expect.poll(() => pixel(thumbnails.last(),160,640)).toEqual(layout);
  await page.getByRole('button',{name:'Hide template drawings'}).click();
  await expect.poll(() => pixel(preview,160,640)).toEqual([40,116,178,255]);
  await expect.poll(() => pixel(thumbnails.last(),160,640)).toEqual(layout);
  await page.getByRole('button',{name:'Show template drawings'}).click();
  await expect.poll(() => pixel(preview,160,640)).toEqual(master);
  await page.locator('.slide-thumbnail').last().click();
  await expect.poll(() => pixel(preview,160,640)).toEqual(layout);
  const picker = page.getByRole('combobox',{name:'Template drawing',exact:true});
  await picker.selectOption({label:'Layout Shape 1'});
  await page.getByRole('textbox',{name:'Layout Shape 1 X',exact:true}).fill('180');
  await page.getByRole('button',{name:'Apply Layout Shape 1 position'}).click();
  await expect.poll(() => pixel(preview,160,640)).toEqual(master);
  await expect.poll(() => pixel(preview,300,640)).toEqual(layout);
  const drawings = async () => (await (await request.get(url,{headers})).json()).data.content.masters[0].layouts[1].decorations;
  await expect.poll(async () => (await drawings())[0].x).toBe(180);
  const green = [37,147,78,255], purple = [113,57,187,255];
  await expect.poll(() => pixel(preview,440,770)).toEqual(green);
  await expect.poll(() => pixel(preview,505,830)).toEqual(purple);
  await picker.selectOption({label:'Layout Group 2'});
  const groupX = page.getByRole('textbox',{name:'Layout Group 2 X',exact:true});
  await expect(groupX).toHaveValue('320');
  await groupX.fill('330');
  await page.getByRole('button',{name:'Apply Layout Group 2 position',exact:true}).click();
  await expect.poll(async () => (await drawings())[1].transform.frame.x).toBe(330);
  await expect.poll(() => pixel(preview,455,770)).toEqual(green);
  await picker.selectOption({label:'Layout Group 2 / Group 1'});
  await page.getByRole('button',{name:'Rotate drawing 90°'}).click();
  await expect.poll(() => pixel(preview,460,840)).toEqual(green);
  await page.getByRole('button',{name:'Flip vertically'}).click();
  await expect.poll(() => pixel(preview,460,760)).toEqual(green);
  await expect.poll(() => pixel(thumbnails.last(),520,825)).toEqual(purple);
  await expect.poll(async () => (await drawings())[1].elements[0].transform).toMatchObject({
    rotation:180,flip:{vertical:true},child:{x:5,y:10,width:60,height:60},
  });
  const response = await request.post(url+'/export/pdf',{headers,timeout:60_000});
  expect(response.status()).toBe(200);
  const pdf = await response.body();
  await info.attach('master-backgrounds.pdf',{body:pdf,contentType:'application/pdf'});
  // The PDF uses normalized floating point components. MuPDF truncates
  // these when rasterizing, so check the original fill and the pixel.
  const pixels = execFileSync(process.platform === 'win32' ? 'python' : 'python3',['-c',`
import sys,json,pymupdf
doc = pymupdf.open(stream=sys.stdin.buffer.read(),filetype='pdf')
observed = []
for page in doc:
    rect = pymupdf.Rect(4,4,8,8)
    fills = [d['fill'] for d in page.get_drawings() if d['fill'] and d['rect'].contains(rect)]
    rgb = [round(c*255) for c in fills[-1]]
    pixel = page.get_pixmap(clip=rect).pixel(0,0)
    assert all(abs(a-b) <= 1 for a,b in zip(rgb,pixel,strict=True)), (rgb,pixel)
    observed.append(rgb)
    surface = page.get_pixmap()
    if page.number:
        for x,y,color in [(460,760,(37,147,78)),(520,825,(113,57,187))]:
            sample = surface.pixel(int(x*.75),int(y*.75))
            assert all(abs(a-b)<=1 for a,b in zip(color,sample,strict=True)), (x,y,color,sample)
    for x,expected in [(160,[18,125,168]), (300,[205,101,59] if page.number else rgb)]:
        sample = surface.pixel(int(x*.75),480)
        assert all(abs(a-b)<=1 for a,b in zip(expected,sample,strict=True)), (page.number,x,expected,sample)
print(json.dumps(observed))
`],{input:pdf});
  expect(JSON.parse(pixels.toString())).toEqual([[40,116,178],[224,239,250]]);
});
