import { test as base, postOffice } from './office-inputs';
import { scatterProof } from './scatter-proof';
import { tracePrefs } from './firefox-startup';
import { navigateCalc, startCalcClock } from './calc-navigation';
import { sampleUtc, waitForCalcPeer } from './calc-timing';
import { readFile } from 'node:fs/promises';
import { resolve } from 'node:path';
// Calc semantic-control UI tests.
// Explicit selection controls and Fill actions cover spreadsheet range editing.
// Browser gestures also support double-click, F2, and typed-character inline edits.
//
// These tests assume a syntra-server is already running at http://localhost:3000
// (it serves both the JSON API and the Glory + Sapid single-page app). Start it with
// `cargo run -p syntra-server` from the workspace root before invoking
// `npx playwright test calc.ui`. The playwright.config.ts `webServer` block
// will reuse the existing server when one is detected.

import { pathToFileURL } from 'node:url';
import { createServer, type ServerResponse } from 'node:http';
import { readExportedSheet } from './helpers';
import type { Browser as PrintBrowser } from 'puppeteer-core';
import { expect, Page, Locator, APIRequestContext, firefox, TestInfo } from '@playwright/test';
import { execFileSync } from 'node:child_process';
import { createHash, randomUUID } from 'node:crypto';

// Playwright cannot print from Firefox. Share the BiDi session within a worker,
// but give every print its own cookies, local storage and page.
const test = base.extend<{}, {printer: PrintBrowser | null}>({
    printer: [async ({browserName}, use) => {
        if (browserName !== 'firefox') return use(null);
        const {launch} = await import(pathToFileURL(require.resolve('puppeteer-core')).href);
        const browser = await launch({
            browser:'firefox', executablePath:process.env.SYNTRA_FIREFOX || firefox.executablePath(),
            // BiDi setViewport on a fresh Firefox window can apply the size
            // but never acknowledge it. CSS @page supplies the print dimensions.
            headless:true, defaultViewport:null, args:['--no-remote'], protocolTimeout:45_000,
            extraPrefsFirefox:{'network.proxy.no_proxies_on':'127.0.0.1, localhost'},
        });
        try {
            await use(browser);
        } finally {
            await browser.close();
        }
    }, {scope:'worker', timeout:60_000}],
});

const APP_BASE = (process.env.API_URL || 'http://localhost:3000').replace(/\/$/, '');
const API_BASE = `${APP_BASE}/api/v1`;

// Must match `AUTH_STORAGE_KEY` in crates/frontend/src/state.rs.
const AUTH_STORAGE_KEY = 'syntra.auth';

interface CalcFixture {
    id: string;
    token: string;
    user: Record<string, unknown>;
}

async function createCalcDoc(request: APIRequestContext): Promise<CalcFixture> {
    // 1. Register a unique user so each test is independent.
    const suffix = `${Date.now()}_${Math.random().toString(36).slice(2, 8)}`;
    const reg = await request.post(`${API_BASE}/auth/register`, {
        data: {
            username: `user_${suffix}`,
            email: `user_${suffix}@test.local`,
            password: 'Test1234!',
        },
    });
    expect(reg.ok(), reg.ok() ? undefined : `Registration failed (${reg.status()}): ${await reg.text()}`).toBeTruthy();
    const regBody = await reg.json();
    const token: string = regBody.data.token;

    // 2. Create a calc document for that user.
    const doc = await request.post(`${API_BASE}/documents`, {
        headers: { Authorization: `Bearer ${token}` },
        data: { name: 'E2E Calc', document_type: 'calc' },
    });
    expect(doc.ok()).toBeTruthy();
    const docBody = await doc.json();
    return { id: docBody.data.id, token, user: regBody.data.user };
}

test.beforeEach(startCalcClock);

async function gotoCalc(page: Page, id: string, token: string, user: Record<string, unknown>, verifyColdStart = false) {
    // Pre-seed auth state so the Glory + Sapid app finds the token in localStorage
    // before its first render and skips the redirect to /login.
    await page.addInitScript(
        ({ key, tok, user }) => {
            localStorage.setItem(
                key,
                JSON.stringify({
                    token: tok,
                    user,
                }),
            );
        },
        { key: AUTH_STORAGE_KEY, tok: token, user },
    );
    await navigateCalc(page, { id, verifyColdStart });
}

/** Locate a body cell by zero-based (rowIdx, colIdx). */
function cellAt(page: Page, row: number, col: number) {
    return page.locator('.sheet-grid tbody tr').nth(row).locator('.cell').nth(col).locator('.cell-button');
}

function namedCell(page: Page, name: string) {
    return page.getByRole('button', { name, exact: true });
}

async function enterCell(page: Page, name: string, value: string, display = value) {
    await namedCell(page, name).click();
    await page.getByRole('textbox', { name: 'Formula', exact: true }).fill(value);
    await page.getByRole('button', { name: 'Apply formula', exact: true }).click();
    await expect(namedCell(page, name)).toHaveText(display);
}

type Point = { row: number, col: number };
type SavedCell = [Point, { formula?: string, value: { type: string, value?: number | string } }];

// These small fixtures only use single-letter columns.
function point(address: string): Point {
    return { row: Number(address.slice(1)) - 1, col: address.charCodeAt(0) - 65 };
}


async function readPrintedPages(pdf: Uint8Array) {
    const pdfjs = await import(pathToFileURL(require.resolve('pdfjs-dist/legacy/build/pdf.mjs')).href);
    const task = pdfjs.getDocument({ data: new Uint8Array(pdf) });
    try {
        const doc = await task.promise;
        const pages: string[] = [];
        for (let i = 1; i <= doc.numPages; ++i) {
            const content = await (await doc.getPage(i)).getTextContent();
            pages.push(content.items.map((item: { str?: string }) => item.str ?? '').join(' '));
        }
        return pages;
    } finally {
        await task.destroy();
    }
}

async function printWorksheet(page: Page, printer: PrintBrowser | null, {id,token,user}: CalcFixture, marker = 'ID001', sheet?: string) {
    const options = {format:'A4' as const,landscape:true,preferCSSPageSize:true,printBackground:true};
    let pdf: Uint8Array;
    if (printer) {
        const context = await printer.createBrowserContext();
        try {
            // A new Firefox container has no parent tab. Create its own window explicitly.
            const start = performance.now();
            const tab = await context.newPage({type:'window'});
            const windowMs = performance.now() - start;
            await tab.evaluateOnNewDocument((auth: string) => localStorage.setItem('syntra.auth',auth),JSON.stringify({token,user}));
            await tab.goto(APP_BASE + '/calc/' + id);
            if (sheet) {
                await expect.poll(() => tab.evaluate((name: string) => {
                    const target = [...document.querySelectorAll<HTMLElement>('.sheet-tabs .sheet-tab')]
                        .find(tab => tab.textContent?.trim() === name || tab.getAttribute('aria-label') === name);
                    target?.click();
                    return Boolean(target);
                }, sheet), {timeout:60_000}).toBe(true);
            }
            // Filtered rows remain in textContent. Wait for the requested
            // sheet AND visible cell before taking a print snapshot.
            await tab.waitForFunction((label:string, name?:string) => {
                const active = document.querySelector('.sheet-tab.active');
                if (name && active?.textContent?.trim() !== name && active?.getAttribute('aria-label') !== name) return false;
                return [...document.querySelectorAll<HTMLElement>('.sheet-grid button')].some(cell =>
                    cell.textContent?.includes(label) && cell.getClientRects().length && getComputedStyle(cell).visibility === 'visible');
            }, {timeout:60_000}, marker, sheet);
            const viewport = await tab.evaluate(() => ({width:innerWidth, height:innerHeight}));
            const printing = performance.now();
            pdf = await tab.pdf(options);
            test.info().annotations.push({type:'calc-print',description:JSON.stringify({
                windowMs, printMs:performance.now() - printing, viewport,
            })});
        } finally {
            await context.close();
        }
    } else {
        await gotoCalc(page,id,token,user);
        if (sheet) {
            const target = page.locator('.sheet-tabs').getByRole('button', {name:sheet, exact:true});
            await target.click();
            await expect(target).toHaveClass(/\bactive\b/);
        }
        await expect(page.locator('.sheet-grid button:visible').filter({hasText:marker}).first()).toBeVisible();
        await expect(namedCell(page,'A90')).toHaveCount(0);
        pdf = await page.pdf(options);
        await expect(page.locator('.calc-print')).toHaveCount(0);
        await expect(page.locator('.sheet-grid')).toBeVisible();
    }
    return pdf;
}

async function uploadWorkbook(request: APIRequestContext, name: string) {
    const {token, user} = await createCalcDoc(request);
    const headers = {Authorization: 'Bearer ' + token};
    const uploaded = await postOffice(request, {
        headers, multipart: {file: {name, mimeType:'application/octet-stream',
            buffer:await readFile(resolve(__dirname,'../../crates/export/tests/fixtures', name))}},
    });
    expect(uploaded.status()).toBe(201);
    const id = (await uploaded.json()).data.document_id;
    expect(id).toBeTruthy();
    return {id, token, user};
}

function filterControls(page: Page) {
    const button = (name: string) => page.getByRole('button', {name, exact: true});
    const tools = async () => {
        await button('View').click();
        await page.getByRole('menuitem', {name: 'Selection tools', exact: true}).click();
    };
    const cell = (name: string) => page.locator('.sheet-grid button[aria-label="' + name + '"]');
    const checkRows = async (filtered: boolean) => {
        const rows = filtered ? [1,2,3,7,8,10] : [1,2,3,4,5,7,8,9,10];
        // Read a single grid revision. Repeated role queries walk every cell in Firefox.
        const group = page.locator('.sheet-grid button[aria-label^="B"]:visible');
        await expect.poll(() => group.evaluateAll(nodes => nodes
            .map(node => node.getAttribute('aria-label'))
            .filter(name => /^B(?:[1-9]|1[01])$/.test(name ?? ''))
        )).toEqual(rows.map(row => 'B' + row));
        await expect(cell('C10')).toHaveText('133');
    };
    return {cell, button, tools, checkRows};
}

test('Calc refreshes filtered pivots after appending rows and reimports the three reports @ui', async ({request,page,browser,browserName},info) => {
    test.setTimeout(120_000);
    const source = 'report-pivots.xlsx';
    const doc = await uploadWorkbook(request,source);
    const headers = {Authorization: 'Bearer ' + doc.token};
    const select = (name: string) => page.locator('.sheet-tabs').getByRole('button',{name,exact:true}).click();
    const {button,tools,cell} = filterControls(page);
    const reports = async () => {
        for (const [sheet,east,north,west] of [['Sum','44','9','20'],['Count','3','1','1'],['Average','22','9','20']]) {
            await select(sheet);
            await expect(cell('B1')).toHaveText('Web');
            await expect(cell('A5')).toHaveText('East');
            await expect(cell('B5')).toHaveText(east);
            await expect(cell('A6')).toHaveText('North');
            await expect(cell('B6')).toHaveText(north);
            await expect(cell('A7')).toHaveText('West');
            await expect(cell('B7')).toHaveText(west);
        }
    };
    await gotoCalc(page,doc.id,doc.token,doc.user);
    await select('Sum');
    await expect(cell('B5')).toHaveText('24');
    await select('Data');
    for (const [address,value] of [['B3','30'],['A10','North'],['B10','9'],['C10','Web'],['D10','Paid']]) {
        await enterCell(page,address,value);
    }
    await tools();
    await page.getByRole('textbox',{name:'Selection range',exact:true}).fill('A1:D10');
    await button('Select range').click();
    await button('Tools').click();
    await page.getByRole('menuitem',{name:'Data tools',exact:true}).click();
    await button('Refresh pivot').click();
    await expect(cell('B5')).toHaveText('44');
    await cell('B5').click();
    await page.keyboard.press('Control+z');
    await expect(cell('B5')).toHaveText('24');
    await expect(cell('A6')).toHaveText('West');
    await page.keyboard.press('Control+y');
    await reports();
    await expect(page.locator('.save-status')).toHaveText('Saved');
    await navigateCalc(page, 'reload');
    await reports();
    const response = await request.post(API_BASE+'/documents/'+doc.id+'/export/xlsx',{headers});
    expect(response.status()).toBe(200);
    const buffer = await response.body();
    const name = 'report-pivots-browser.xlsx';
    const mimeType = 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet';
    const original = await readFile(resolve(__dirname,'../../crates/export/tests/fixtures',source));
    await info.attach(source,{body:original,contentType:mimeType});
    await info.attach(name,{body:buffer,contentType:mimeType});
    const uploaded = await postOffice(request, {headers,multipart:{file:{name,buffer,mimeType}}});
    expect(uploaded.status()).toBe(201);
    const id = (await uploaded.json()).data.document_id;
    expect(id).toBeTruthy();
    expect(id).not.toBe(doc.id);
    await gotoCalc(page,id,doc.token,doc.user);
    await reports();
    await select('Data');
    await enterCell(page,'B3','50');
    await select('Average');
    await button('Tools').click();
    await page.getByRole('menuitem',{name:'Data tools',exact:true}).click();
    await button('Refresh pivot').click();
    await expect(cell('B5')).toHaveText('32');
    await info.attach('browser-pivots.json',{contentType:'application/json',body:JSON.stringify({
        browser:browserName,browser_version:browser.version(),result:'passed',
        source_sha256:createHash('sha256').update(original).digest('hex'),
        export_sha256:createHash('sha256').update(buffer).digest('hex'),
    })});
});

for (const stem of ['linked-series', 'named-series', 'dynamic-series', 'index-series']) {
    const indexed = stem === 'index-series';
    const dynamic = indexed || stem === 'dynamic-series';
    test('Calc refreshes linked chart series after a source column insertion and reimport (' + stem + ') @ui', async ({request,page,browser,browserName},info) => {
        test.setTimeout(120_000);
        const doc = await uploadWorkbook(request, stem + '.xlsx');
        const headers = {Authorization: 'Bearer ' + doc.token};
        const select = (name: string) => page.locator('.sheet-tabs').getByRole('button', {name,exact:true}).click();
        const drawing = page.locator('img.calc-sheet-drawings');
        async function checkPlot(updated: boolean) {
            await expect(drawing).toBeVisible();
            await expect.poll(() => drawing.evaluate((image: HTMLImageElement) => {
                const svg = new DOMParser().parseFromString(atob(image.src.split(',')[1]), 'image/svg+xml');
                return Array.from(svg.querySelectorAll('text'), node => node.textContent);
            })).toEqual(expect.arrayContaining(updated ?
                ['Revenue','Returns','East','Central','South','7.5',...(dynamic ? ['17'] : [])] :
                ['Sales','Returns','East','West','South']));
        }
        await gotoCalc(page,doc.id,doc.token,doc.user);
        await checkPlot(false);
        await select("Q1's Data");
        await namedCell(page,'B1').click();
        await page.getByRole('button',{name:'Insert column',exact:true}).first().click();
        await expect(namedCell(page,'C1')).toHaveText('Sales');
        await enterCell(page,'C1','Revenue');
        await enterCell(page,'D3','7.5');
        if (dynamic) await enterCell(page,'C4','17');
        await select('Places');
        await enterCell(page,'A3','Central');
        if (indexed) await enterCell(page,'B4','1');
        await select('Report');
        await checkPlot(true);
        await expect(page.locator('.save-status')).toHaveText('Saved');
        await navigateCalc(page, 'reload');
        await checkPlot(true);
        const response = await request.post(API_BASE+'/documents/'+doc.id+'/export/xlsx',{headers});
        expect(response.status()).toBe(200);
        const buffer = await response.body();
        const name = stem + '-browser.xlsx';
        const mimeType = 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet';
        await info.attach(name,{body:buffer,contentType:mimeType});
        const upload = await postOffice(request, {headers,multipart:{file:{name,buffer,mimeType}}});
        expect(upload.status()).toBe(201);
        const id = (await upload.json()).data.document_id;
        expect(id).toBeTruthy();
        expect(id).not.toBe(doc.id);
        const saved = (await (await request.get(API_BASE+'/documents/'+id,{headers})).json()).data.content;
        const [report,inputs,places] = saved.sheets;
        const chart = report.charts[0];
        expect(chart.cached_data.labels).toEqual(['East','Central','South']);
        expect(chart.cached_data.datasets[0]).toMatchObject({name:'Revenue',values:[10,20,dynamic ? 17 : 5]});
        expect(chart.cached_data.datasets[1]).toMatchObject({name:'Returns',values:[1,7.5,3]});
        if (stem !== 'linked-series') {
            expect(chart.source.Series[0]).toMatchObject({
                name: {kind:'Named',scope_sheet_id:report.id,name:'DisplayName'},
                labels: {kind:'Named',name:'Regions'},
                values: {kind:'Named',name:'Amounts'},
            });
            expect(chart.source.Series[0].values.scope_sheet_id).toBeUndefined();
            expect(chart.source.Series[1].values).toEqual({kind:'Named',scope_sheet_id:inputs.id,name:'Amounts'});
            const area = (sheet_id: string, start: string, end = start) => ({
                sheet_id, start: point(start), end: point(end),
            });
            const anchor = area(inputs.id, 'C2');
            const block = area(inputs.id, 'C2', 'C8');
            const count = {Read:{kind:'Count', adjustment:0, area:indexed ? area(places.id, 'B2', 'B8') : block}};
            const globalValues = indexed
                ? {shape:{Span:[anchor, {shape:{Function:{function:'Index', source:block, parameters:[count]}}}]}}
                : dynamic
                    ? {shape:{Function:{function:'Offset', source:anchor, parameters:[{Fixed:0}, {Fixed:0}, count, {Fixed:1}]}}}
                    : area(inputs.id, 'C2', 'C4');
            const localValues = dynamic
                ? {shape:{Union:[area(inputs.id, 'D2', 'D3'), indexed ? area(places.id, 'C7') : area(inputs.id, 'D7')]}}
                : area(inputs.id, 'D2', 'D4');
            expect(saved.named_ranges).toEqual(expect.arrayContaining([
                {name:'Amounts', ...globalValues},
                {name:'Amounts', scope_sheet_id:inputs.id, ...localValues},
            ]));
        } else expect(chart.source.Series[1]).toMatchObject({
            name:{sheet_id:inputs.id,start:point('D1')},
            values:{sheet_id:inputs.id,start:point('D2'),end:point('D4')},
            labels:{sheet_id:places.id,start:point('A2'),end:point('A4')},
        });
        await gotoCalc(page,id,doc.token,doc.user);
        await checkPlot(true);
        const original = await readFile(resolve(__dirname,'../../crates/export/tests/fixtures',stem+'.xlsx'));
        await info.attach(stem+'.xlsx',{body:original,contentType:mimeType});
        await info.attach('browser-series.json',{contentType:'application/json',body:JSON.stringify({
            stem,browser:browserName,browser_version:browser.version(),result:'passed',
            source_sha256:createHash('sha256').update(original).digest('hex'),
            export_sha256:createHash('sha256').update(buffer).digest('hex'),
        })});
    });
}

test('Calc prints all worksheet pages with manual hiding and filters @ui', async ({request, page, printer}) => {
    test.setTimeout(120_000);
    const doc = await uploadWorkbook(request, 'filtered.xlsx');
    const pdf = await printWorksheet(page, printer, doc, 'PASSA');
    const pages = await readPrintedPages(pdf);
    expect(pages).toHaveLength(1);
    expect(pages[0]).toMatch(/PASSA.*PASSB.*BLANK.*TOTAL.*133/s);
    expect(pages[0]).not.toMatch(/MANUAL|BYVALUE|BYLOW|BYHIGH/);
});

test('Calc separates manual hiding from filter history and new filters @ui', async ({request, page}, info) => {
    test.setTimeout(120_000);
    const {id, token, user} = await uploadWorkbook(request, 'filtered.xlsx');
    await gotoCalc(page, id, token, user, true);
    const {cell, button, tools, checkRows} = filterControls(page);
    await checkRows(true);
    const original = await cell('B3').elementHandle();
    expect(original).not.toBeNull();
    await cell('B3').click();
    await page.keyboard.press('ArrowDown');
    await expect(page.getByRole('textbox', {name: 'Cell address or named range', exact: true})).toHaveValue('B7');
    await tools();
    const verify = async (filtered: boolean) => {
        await checkRows(filtered);
        expect(await original!.evaluate(node => node.isConnected)).toBe(true);
    };
    const measure = (name: string, action: () => Promise<void>, filtered: boolean) =>
        test.step(name + ' and verify visible rows', async () => {
            const start = performance.now();
            await action();
            await verify(filtered);
            await page.evaluate(() => new Promise<void>(done =>
                requestAnimationFrame(() => requestAnimationFrame(() => done()))));
            return [start, performance.now()];
        });
    const before = /^calc-ui-[a-f0-9]{32}$/.test(info.config.metadata.benchmark?.batch) ? sampleUtc() : null;
    const round = await waitForCalcPeer(info.parallelIndex, 'filter');
    const clearMs = await measure('Clear filter', () => button('Clear filter').click(), false);
    await cell('B2').click();
    if (round !== null) expect(await waitForCalcPeer(info.parallelIndex, 'undo')).toBe(round);
    const undoMs = await measure('Undo', () => page.keyboard.press('Control+z'), true);
    if (round !== null) expect(await waitForCalcPeer(info.parallelIndex, 'redo')).toBe(round);
    const redoMs = await measure('Redo', () => page.keyboard.press('Control+y'), false);
    await info.attach('calc-filter-timing', {contentType:'application/json', body:Buffer.from(JSON.stringify({
        project:info.project.name, browser:page.context().browser()?.version(),
        profile:process.env.SYNTRA_E2E_PROFILE, repeat:info.repeatEachIndex,
        round, timeOrigin: performance.timeOrigin, utcSamples:before && [before, sampleUtc()], actions:{clearMs, undoMs, redoMs},
    }))});
    await cell('B4').click();
    await page.getByRole('textbox', {name:'Column filter',exact:true}).fill('ast');
    await button('Filter column').click();
    await expect(page.getByRole('textbox', {name: 'Cell address or named range', exact: true})).toHaveValue('B1');
    await expect(cell('B4')).toBeHidden();
    await expect(cell('B6')).toBeHidden();
    await expect(cell('B5')).toHaveText('East');
});

test('Calc separates manual hiding from edited filter criteria across reload @ui', async ({request, page}) => {
    test.setTimeout(120_000);
    const {id, token, user} = await uploadWorkbook(request, 'filtered.xlsx');
    await gotoCalc(page, id, token, user);
    const {cell, button, tools, checkRows} = filterControls(page);
    await checkRows(true);
    await tools();
    await cell('B8').click();
    await page.getByRole('textbox', {name:'Column filter', exact:true}).fill('ast');
    const [saved] = await Promise.all([
        page.waitForResponse(response => response.request().method() === 'PUT'
            && response.url() === API_BASE + '/documents/' + id),
        button('Filter column').click(),
    ]);
    expect(saved.ok()).toBe(true);
    const checkEdited = async () => {
        await expect(cell('B3')).toHaveText('East');
        // Replacing the value list drops blank B8 but keeps the bounds on C.
        for (const row of [4, 5, 6, 8, 9, 11]) await expect(cell('B' + row)).toBeHidden();
        await expect(cell('B7')).toHaveText('East');
    };
    await checkEdited();
    await expect(page.locator('.save-status')).toHaveText('Saved');
    await navigateCalc(page, 'reload');
    await checkEdited();
    await tools();
    await button('Clear filter').click();
    await checkRows(false);
});

test('Calc dynamic spills resize and recover after reimport @ui', async ({request,page,browser,browserName},info) => {
    test.setTimeout(180_000);
    const source = 'spill.xlsx';
    const doc = await uploadWorkbook(request,source);
    const {cell} = filterControls(page);
    const headers = {Authorization:'Bearer ' + doc.token};
    const mimeType = 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet';
    const hashes:Record<string,string> = {};
    const attach = async (name:string,body:Buffer) => {
        hashes[name] = createHash('sha256').update(body).digest('hex');
        await info.attach(name,{body,contentType:mimeType});
    };
    await attach(source,await readFile(resolve(__dirname,'../../crates/export/tests/fixtures',source)));
    let id = doc.id;
    await gotoCalc(page,id,doc.token,doc.user);
    const url = () => API_BASE+'/documents/'+id;
    const version = async () => (await (await request.get(url(),{headers})).json()).data.version;
    const check = async (total:string, third:string, fourth:string, last='STOP') => {
        const blocked = total === '#SPILL!';
        for (const [key,value] of [['F1',total],['C2',blocked ? total : '5'],['D2',blocked ? '' : '7'],
            ['D3',third],['D4',fourth],['D6',last],['F2',blocked ? '1' : '8'],['H3','2']]) {
            await expect(cell(key)).toHaveText(value);
        }
    };
    await check('32','11','');
    for (const [stage,rows,total,third,fourth,last] of [
        ['grown','3','60','11','15','STOP'], ['shrunk','1','12','','','STOP'],
        ['blocked','5','#SPILL!','','','STOP'], ['restored','','140','11','15','23'],
    ]) {
        const before = await version();
        if (rows) {
            await enterCell(page,'A1',rows);
        } else {
            await cell('D6').click();
            await page.keyboard.press('Delete');
        }
        await check(total,third,fourth,last);
        await expect.poll(version,{timeout:30_000}).toBeGreaterThan(before);
        await expect(page.locator('.save-status')).toHaveText('Saved');
        const response = await request.post(url()+'/export/xlsx',{headers});
        expect(response.status()).toBe(200);
        const buffer = await response.body();
        const name = 'spill-'+stage+'.xlsx';
        await attach(name,buffer);
        const uploaded = await postOffice(request, {headers,multipart:{file:{name,buffer,mimeType}}});
        expect(uploaded.status()).toBe(201);
        const next = (await uploaded.json()).data.document_id;
        expect(next).toBeTruthy();
        expect(next).not.toBe(id);
        id = next;
        await gotoCalc(page,id,doc.token,doc.user);
        await check(total,third,fourth,last);
    }
    await enterCell(page,'B1','3');
    await expect(cell('D6')).toHaveText('32');
    await expect(cell('F1')).toHaveText('185');
    await info.attach('browser-spill.json',{contentType:'application/json',body:JSON.stringify({
        browser:browserName,browser_version:browser.version(),result:'passed',hashes,
    })});
});

test('Calc fixed arrays recalculate covered cells and survive save and reload @ui', async ({request,page}) => {
    test.setTimeout(90_000);
    const {id,token,user} = await uploadWorkbook(request, 'arrays.xlsx');
    const headers = {Authorization:'Bearer ' + token};
    const url = API_BASE + '/documents/' + id;
    const load = async () => (await (await request.get(url, {headers})).json()).data;
    const original = await load();
    await gotoCalc(page,id,token,user);
    const {cell} = filterControls(page);
    await expect(cell('F3')).toHaveText('152');
    await expect(cell('D3')).toHaveText('12');
    await expect(cell('H3')).toContainText('#DIV/0!');
    await enterCell(page,'A2','5');
    await expect(cell('F3')).toHaveText('182');
    await expect(cell('F4')).toHaveText('64');
    await expect.poll(async () => (await load()).version, {timeout:30_000}).toBeGreaterThan(original.version);
    await expect(page.locator('.save-status')).toHaveText('Saved');
    const saved = (await load()).content;
    const records = new Map<string, any>(saved.sheets[0].cells.map(([p,c]:SavedCell) =>
        [String.fromCharCode(65+p.col) + (p.row+1), c]));
    expect(records.get('D3')).toMatchObject({array:{member:{row:1,col:1}},value:{type:'Number',value:12}});
    expect(records.get('C2').array).toEqual({anchor:{rows:3,cols:2}});
    const response = await request.post(url + '/export/xlsx',{headers});
    expect(response.ok()).toBeTruthy();
    const {arrays,caches,formulas} = readExportedSheet(await response.body());
    expect(arrays).toEqual({C2:'C2:D4',E2:'E2:E4',F2:'F2',G2:'G2:G4',H2:'H2:H4'});
    expect(Object.keys(formulas).sort()).toEqual(['C2','E2','F2','F3','F4','G2','H2']);
    expect(caches).toMatchObject({C2:'10', D3:'12', E2:'40', F2:'106', F3:'182', F4:'64', G2:'8', H3:'#DIV/0!'});
    await navigateCalc(page, 'reload');
    await expect(cell('F3')).toHaveText('182');
    await expect(cell('H2')).toHaveText('4');
    const reopened = await load();
    await enterCell(page,'B3','10');
    for (const [address, value] of Object.entries({D3:'20', E3:'30', G3:'10', F2:'118', F3:'202'})) {
        await expect(cell(address)).toHaveText(value);
    }
    await expect.poll(async () => (await load()).version, {timeout:30_000}).toBeGreaterThan(reopened.version);
    await expect(page.locator('.save-status')).toHaveText('Saved');
    await navigateCalc(page, 'reload');
    await expect(cell('D3')).toHaveText('20');
    await expect(cell('F3')).toHaveText('202');
});

for (const epoch of [1900, 1904]) {
    test('Calc recalculates the function catalog and saves typed caches in ' + epoch + ' @ui', async ({request, page}) => {
        test.setTimeout(90_000);
        const {id,token,user} = await uploadWorkbook(request, 'functions-' + epoch + '.xlsx');
        const headers = {Authorization:'Bearer ' + token};
        const url = API_BASE + '/documents/' + id;
        const load = async () => (await (await request.get(url, {headers})).json()).data;
        const original = await load();
        const catalog = JSON.parse(await readFile(resolve(__dirname, '../../tests/office/formulas.json'), 'utf8'));
        await gotoCalc(page,id,token,user);
        const {cell} = filterControls(page);
        await expect(cell('D2')).toHaveText('12');
        await expect(cell('F2')).toContainText('#N/A');
        await expect(cell('D8')).toHaveText('low');
        await enterCell(page, 'A2', '12');
        await expect(cell('D2')).toHaveText('20');
        await expect(cell('D8')).toHaveText('high');
        await expect.poll(async () => (await load()).version, {timeout:30_000}).toBeGreaterThan(original.version);
        await expect(page.locator('.save-status')).toHaveText('Saved');
        const saved = (await load()).content;
        expect(saved.metadata.date1904 === true).toBe(epoch === 1904);
        const records = new Map<string, any>(saved.sheets[0].cells.map(([p,c]:SavedCell) =>
            [String.fromCharCode(65+p.col) + (p.row+1), c]));
        const response = await request.post(url + '/export/xlsx',{headers});
        expect(response.ok()).toBeTruthy();
        const {formulas} = readExportedSheet(await response.body());
        expect(Object.keys(formulas)).toHaveLength(4 * catalog.length + 1);
        expect(formulas.C3).toEqual({formula:'$A$2*10', cached:'120', type:'n'});
        const today = Date.now()/86400000 + (epoch === 1904 ? 24107 : 25569);
        for (const [row, entry] of catalog.entries()) {
            for (const [col, example] of entry.cases.entries()) {
                const key = 'DEFG'[col] + (row+2);
                const value = example.at(-1);
                const input = records.get(key);
                const output = formulas[key];
                expect(input.formula,key).toBe('=' + example[0]);
                expect(output.formula,key).toBe(example[0]);
                if (value === '@now' || value === '@today') {
                    expect(input.value.type).toBe('Number');
                    expect(output.type).toBe('n');
                    for (const actual of [input.value.value, Number(output.cached)]) {
                        if (value === '@now') expect(Math.abs(actual-today)).toBeLessThan(120/86400);
                        else expect([Math.floor(today),Math.floor(today-120/86400)]).toContain(actual);
                    }
                    continue;
                }
                const [kind, type] = typeof value === 'boolean' ? ['Boolean','b'] :
                    typeof value === 'number' ? ['Number','n'] : value.startsWith('#') ? ['Error','e'] : ['Text','str'];
                expect(input.value, key).toEqual({type:kind, value});
                expect(output.type, key).toBe(type);
                expect(output.cached,key).toBe(String(type === 'b' ? Number(value) : value));
            }
        }
        await navigateCalc(page, 'reload');
        await expect(cell('D2')).toHaveText('20');
        await expect(cell('D8')).toHaveText('high');
    });
}

test('Calc rejects duplicate coordinates before initial display or save @ui', async ({request, page}) => {
    const doc = await createCalcDoc(request);
    const cells = ['first', 'second'].map(value => [{row:0,col:0}, {value:{type:'Text', value}}]);
    let saves = 0;
    await page.route('**/api/v1/documents/' + doc.id, async route => {
        if (route.request().method() !== 'GET') {
            if (route.request().method() === 'PUT') saves++;
            return route.continue();
        }
        const response = await route.fetch();
        const json = await response.json();
        json.data.content.sheets[0].cells = cells;
        await route.fulfill({response, json});
    });
    await gotoCalc(page, doc.id, doc.token, doc.user);
    const {button, cell} = filterControls(page);
    await expect(page.locator('.editor-conflict')).toContainText('Invalid server workbook');
    await expect(cell('A1')).toHaveText('');
    await expect(button('Use server version')).toBeDisabled();
    await expect(button('Keep my version')).toBeDisabled();
    const download = page.waitForEvent('download');
    await button('Download both versions').click();
    const file = await (await download).path();
    expect(JSON.parse(await readFile(file, 'utf8')).remote.sheets[0].cells).toEqual(cells);
    await button('Save').click();
    await expect(page.locator('.editor-conflict')).toBeVisible();
    expect(saves).toBe(0);
});

test('Calc filters colors across conditional fills, styled blanks and font colors @ui', async ({request, page, printer}) => {
    test.setTimeout(120_000);
    const doc = await uploadWorkbook(request, 'colored.xlsx');
    // The browser prints the active sheet. Select and validate each tab separately.
    for (const [name, expected] of [['Font', [3,4,7]], ['Fill', [2,4,5]]] as const) {
        const pages = await readPrintedPages(await printWorksheet(page, printer, doc, 'SHADE' + expected[0], name));
        expect(pages).toHaveLength(1);
        expect(pages[0].match(/SHADE\d/g)).toEqual(expected.map(i => 'SHADE' + i));
    }
    if (printer) await gotoCalc(page, doc.id, doc.token, doc.user);
    const {cell, button, tools} = filterControls(page);
    const check = (rows: number[]) => expect(page.locator('.sheet-grid button[aria-label^="A"]:visible')
        .filter({hasText:/^SHADE/})).toHaveText(rows.map(row => 'SHADE' + row));
    await check([2,4,5]);
    await cell('B2').click();
    await page.getByRole('textbox', {name:'Formula', exact:true}).fill('90');
    // Complete an autosave while a validation message is on screen.
    let release!: () => void;
    const gate = new Promise<void>(resolve => { release = resolve; });
    await page.route(`**/api/v1/documents/${doc.id}`, async route => {
        if (route.request().method() === 'PUT') await gate;
        await route.continue();
    });
    const query = page.getByRole('textbox', {name:'Column filter', exact:true});
    const error = page.locator('.filter-error');
    const status = page.locator('.save-status');
    try {
        await button('Apply formula').click();
        await check([4,5]);
        await expect(status).toHaveText('Saving…');
        await tools();
        await cell('B1').click();
        await query.fill('#ZZZZZZ');
        await button('Filter fill').click();
        await expect(error).toContainText('Enter a color');
    } finally {
        release();
    }
    await expect(status).toHaveText('Saved',{timeout:30_000});
    await expect(error).toContainText('Enter a color');
    await check([4,5]);
    await query.fill('#dd2233');
    await expect(error).toBeEmpty();
    await button('Filter fill').click();
    await check([2,6,7]);
    await query.fill('3366ff');
    await button('Filter font').click();
    await check([3,4,7]);
    await cell('B1').click();
    await page.keyboard.press('Control+z');
    await check([2,6,7]);
    await page.keyboard.press('Control+y');
    await check([3,4,7]);
    await expect(page.locator('.save-status')).toHaveText('Saved',{timeout:30_000});
    await navigateCalc(page, 'reload');
    await check([3,4,7]);
    await tools();
    await cell('B1').click();
    await query.fill('none');
    await button('Filter fill').click();
    await check([3,8]);
    await query.fill('auto');
    await button('Filter font').click();
    await check([2,5,6,8]);
});

test('Calc filters colors within shared and inline cell text @ui', async ({request, page, printer}) => {
    test.setTimeout(120_000);
    const doc = await uploadWorkbook(request, 'rich-colors.xlsx');
    const pages = await readPrintedPages(await printWorksheet(page, printer, doc, 'RUN2'));
    expect(pages).toHaveLength(1);
    expect(pages[0].match(/RUN\d/g)).toEqual(['RUN2','RUN4','RUN7']);
    expect(pages[0].match(/blue/g)).toHaveLength(2);
    if (printer) await gotoCalc(page, doc.id, doc.token, doc.user);
    const {cell, button, tools} = filterControls(page);
    const check = (rows: number[]) => expect(page.locator('.sheet-grid button[aria-label^="A"]:visible')
        .filter({hasText:/^RUN/})).toHaveText(rows.map(row => 'RUN' + row));
    await check([2,4,7]);
    const blue = cell('B2').locator('.calc-text-run').nth(1);
    await expect(blue).toHaveText('blue');
    await expect(blue).toHaveCSS('color', 'rgb(51, 102, 255)');
    await expect(cell('B2')).toHaveText('\u7532 & blue \u{1f600}');
    await tools();
    await cell('B1').click();
    const query = page.getByRole('textbox', {name:'Column filter', exact:true});
    await query.fill('auto');
    await button('Filter font').click();
    await check([2,3,6,7,8]);
    await query.fill('#000000');
    await button('Filter font').click();
    await check([5,6]);
    await query.fill('3366FF');
    await button('Filter font').click();
    await check([2,4,7]);
    await cell('B2').click();
    await page.getByRole('textbox', {name:'Formula', exact:true}).fill('changed');
    await button('Apply formula').click();
    await check([4,7]);
    await cell('B1').click();
    await page.keyboard.press('Control+z');
    await check([2,4,7]);
    await expect(blue).toHaveCSS('color', 'rgb(51, 102, 255)');
    await page.keyboard.press('Control+y');
    await check([4,7]);
    await expect(page.locator('.save-status')).toHaveText('Saved',{timeout:30_000});
    await navigateCalc(page, 'reload');
    await check([4,7]);
    await expect(cell('B7').locator('.calc-text-run').nth(1)).toHaveCSS('color', 'rgb(51, 102, 255)');
});

for (const system of [1900, 1904]) {
    test('Calc groups dates across month and minute boundaries in ' + system + ' @ui', async ({request, page, printer}) => {
        test.setTimeout(120_000);
        const doc = await uploadWorkbook(request, 'grouped-' + system + '.xlsx');
        const pages = await readPrintedPages(await printWorksheet(page, printer, doc, 'LEAPDAY'));
        expect(pages).toHaveLength(1);
        expect(pages[0]).toMatch(/FEBSTART.*LEAPDAY.*MINUTE.*BLANKROW.*STRINGROW/s);
        expect(pages[0]).not.toMatch(/JANEND|OTHER|AFTERMIN|LOOKALIKE|OLD/);
        if (printer) await gotoCalc(page, doc.id, doc.token, doc.user);
        const {cell, button, tools} = filterControls(page);
        const original = ['FEBSTART', 'LEAPDAY', 'MINUTE', 'BLANKROW', 'STRINGROW'];
        const changed = ['FEBSTART', 'MINUTE', 'AFTERMIN'];
        const check = (expected: string[]) => expect(page.locator('.sheet-grid button[aria-label^="A"]:visible')
            .filter({hasText:/^(JANEND|FEBSTART|LEAPDAY|OTHER|MINUTE|AFTERMIN|BLANKROW|STRINGROW|LOOKALIKE|OLD)$/}))
            .toHaveText(expected);
        await check(original);
        await cell('B4').click();
        await page.keyboard.press('ArrowDown');
        await expect(cell('B6')).toBeFocused();
        await tools();
        await cell('B1').click();
        const query = page.getByRole('textbox', {name:'Column filter', exact:true});
        await query.fill('2023-02-29');
        await button('Filter dates').click();
        await expect(page.locator('.filter-error')).toContainText('Enter dates');
        await check(original);
        await query.fill('2024-02-01, 2025');
        await button('Filter dates').click();
        await check(changed);
        await cell('B1').click();
        await page.keyboard.press('Control+z');
        await check(original);
        await page.keyboard.press('Control+y');
        await check(changed);
        await expect(page.locator('.save-status')).toHaveText('Saved', {timeout:30_000});
        await navigateCalc(page, 'reload');
        await check(changed);
    });
}

test('Calc ranks numeric rows, includes ties and persists percentage criteria @ui', async ({request, page}) => {
    test.setTimeout(120_000);
    const {id, token, user} = await uploadWorkbook(request, 'ranked.xlsx');
    await gotoCalc(page, id, token, user);
    const {cell, button, tools} = filterControls(page);
    const check = async (rows: number[]) => {
        await expect(page.locator('.sheet-grid button[aria-label^="B"]:visible')
            .filter({hasText:/^ITEM/})).toHaveText(rows.map(r => 'ITEM' + r));
    };
    await check([4,5,6]);
    await tools();
    await cell('C2').click();
    const amount = page.getByRole('textbox', {name:'Column filter',exact:true});
    await amount.fill('101%');
    await button('Bottom N or %').click();
    await expect(page.locator('.filter-error')).toContainText('1% to 100%');
    await check([4,5,6]);
    await amount.fill('1');
    await button('Top N or %').click();
    await check([5]);
    await amount.fill('25%');
    await button('Bottom N or %').click();
    await check([8,9,10]);
    await expect(page.locator('.save-status')).toHaveText('Saved',{timeout:30_000});
    await navigateCalc(page, 'reload');
    await check([8,9,10]);
    await cell('C8').click();
    await page.getByRole('textbox', {name:'Formula', exact:true}).fill('100');
    await button('Apply formula').click();
    await check([9,10]);
    await expect(cell('C9')).toBeFocused();
    await page.keyboard.press('Control+z');
    await check([8,9,10]);
    await expect(cell('C8')).toHaveText('5');
});

test('Calc keeps hidden tabs out of navigation and preserves their formulas @ui', async ({request, page}) => {
    const {id, token, user} = await uploadWorkbook(request, 'visibility.xlsx');
    await gotoCalc(page, id, token, user);
    const tabs = page.locator('.sheet-tabs .sheet-tab');
    const active = page.locator('.sheet-tab.active');
    const button = (name: string) => page.getByRole('button', {name, exact: true});
    const manage = async () => {
        await button('View').click();
        await page.getByRole('menuitem', {name: 'Sheet tools', exact: true}).click();
    };
    await expect(tabs).toHaveText(['Overview', 'Notes']);
    await expect(active).toHaveAccessibleName('Overview');
    await expect(namedCell(page, 'B1')).toHaveText('18');
    await page.getByRole('textbox', {name: 'Cell address or named range', exact: true}).fill('SecretInput');
    await button('Go to cell').click();
    await expect(active).toHaveAccessibleName('Overview');
    await expect(namedCell(page, 'A1')).toHaveText('OVERVIEW');
    await button('Edit').click();
    await page.getByRole('menuitem', {name: 'Find', exact: true}).click();
    await page.getByRole('textbox', {name: 'Find', exact: true}).fill('E');
    await page.getByRole('textbox', {name: 'Replace with', exact: true}).fill('e');
    await button('Replace all').click();
    await expect(namedCell(page, 'A1')).toHaveText('OVeRVIeW');
    await manage();
    await expect(button('Unhide Internal')).toHaveCount(0);
    await button('Hide sheet').click();
    await expect(tabs).toHaveText(['Notes']);
    await expect(page.locator('.save-status')).toHaveText('Saved');
    await button('Hide sheet').click();
    await expect(tabs).toHaveText(['Notes']);
    await expect(page.locator('.save-status')).toHaveText('Keep at least one worksheet visible.');
    await button('Unhide Inputs').click();
    await expect(active).toHaveAccessibleName('Inputs');
    await expect(namedCell(page, 'A1')).toHaveText('HIDDENINPUT');
    await enterCell(page, 'B1', '17');
    await button('Unhide Overview').click();
    await expect(namedCell(page, 'B1')).toHaveText('28');
    await button('Move sheet right').click();
    await expect(tabs).toHaveText(['Inputs', 'Notes', 'Overview']);
    await expect(active).toHaveAccessibleName('Overview');
    await button('Hide sheet').click();
    await expect(tabs).toHaveText(['Inputs', 'Notes']);
    await expect(page.locator('.save-status')).toHaveText('Saved');
    await navigateCalc(page, 'reload');
    await expect(tabs).toHaveText(['Inputs', 'Notes']);
    await manage();
    await expect(button('Unhide Internal')).toHaveCount(0);
    await button('Unhide Overview').click();
    await expect(namedCell(page, 'B1')).toHaveText('28');
});

test('Calc resolves scoped names across sheets in the formula worker @ui', async ({request, page}) => {
    const {id, token, user} = await uploadWorkbook(request, 'scopes.xlsx');
    const ready = page.waitForEvent('worker', w => w.url().endsWith('/assets/calc-worker.js'));
    await gotoCalc(page, id, token, user);
    await ready;
    const select = (name: string) => page.locator('.sheet-tabs').getByRole('button', {name, exact: true}).click();
    await expect(namedCell(page, 'B1')).toHaveText('5');
    await expect(namedCell(page, 'C1')).toHaveText('8');
    const general = namedCell(page, 'D1').locator('xpath=ancestor::td[1]');
    await enterCell(page, 'D1', '=IF(OffsetValue=7,"initial",42)', 'initial');
    await expect(general).toHaveClass(/cell-align-left/);
    await select('Report');
    await expect(namedCell(page, 'B1')).toHaveText('72');
    await select('East');
    await expect(namedCell(page, 'B1')).toHaveText('18');
    await enterCell(page, 'A1', '17');
    await expect(namedCell(page, 'B1')).toHaveText('28');
    await select('West');
    await expect(namedCell(page, 'C1')).toHaveText('18');
    await expect(namedCell(page, 'B1')).toHaveText('5');
    await expect(namedCell(page, 'D1')).toHaveText('42');
    await expect(general).toHaveClass(/cell-align-right/);
    await expect(page.locator('.save-status')).toHaveText('Saved');
    await navigateCalc(page, 'reload');
    await expect(namedCell(page, 'D1')).toHaveText('42');
    await expect(general).toHaveClass(/cell-align-right/);
});

test('Calc prints all worksheet pages with cropped drawings and repeated titles @ui', async ({request, page, printer}, info) => {
    test.setTimeout(120_000);
    const doc = await uploadWorkbook(request, 'drawing-areas.xlsx');
    await checkDrawingPages(await printWorksheet(page, printer, doc, 'START'), info, 'original');
    if (printer) await gotoCalc(page, doc.id, doc.token, doc.user);
    for (const command of ['Insert row', 'Insert column']) {
        await page.getByRole('textbox', {name:'Cell address or named range',exact:true}).fill('F36');
        await page.getByRole('button', {name:'Go to cell',exact:true}).click();
        const saved = page.waitForResponse(response => response.request().method() === 'PUT' &&
            response.url().endsWith('/documents/' + doc.id) && response.ok());
        await page.getByRole('button', {name:command, exact:true}).first().click();
        await saved;
    }
    await checkDrawingPages(await printWorksheet(page, printer, doc, 'START'), info, 'edited');
});

async function checkDrawingPages(pdf: Uint8Array, info: TestInfo, label: string) {
    await info.attach('drawing-areas-' + label, {body:Buffer.from(pdf),contentType:'application/pdf'});
    const canvas = require('@napi-rs/canvas');
    Object.assign(globalThis, { DOMMatrix: canvas.DOMMatrix, ImageData: canvas.ImageData, Path2D: canvas.Path2D });
    const pdfjs = await import(pathToFileURL(require.resolve('pdfjs-dist/legacy/build/pdf.mjs')).href);
    const task = pdfjs.getDocument({data:new Uint8Array(pdf), standardFontDataUrl:
        pathToFileURL(resolve(__dirname, '../node_modules/pdfjs-dist/standard_fonts/')).href + '/'});
    try {
        const document = await task.promise;
        expect(document.numPages).toBe(3);
        // Render in CSS pixels. Use the repeated corner marker as the origin
        // to remove the browser's page margin and paper rounding.
        const colors = [0x00c000, 0xff8000, 0xff0000, 0x0000ff, 0xff00ff, 0x00cccc];
        const expected = [
            [[0,0,18,14],null,[80,20,40,24],[312,92,20,32],[174,668,40,24],null],
            [[0,0,18,14],null,null,null,[174,20,40,40],null],
            [[0,0,18,14],null,null,null,null,[290,68,42,36]],
        ];
        for (let i = 0; i < document.numPages; ++i) {
            const sheet = await document.getPage(i + 1);
            const text = (await sheet.getTextContent()).items.map((item: {str?:string}) => item.str ?? '').join(' ');
            expect(text).toContain(['START','END','LAST'][i]);
            expect(text).toContain(i === 2 ? 'SECOND' : 'FIRST');
            expect(text).not.toContain('OMITTED');
            expect(text.includes('Regional sales')).toBe(i === 2);
            const viewport = sheet.getViewport({scale:4/3});
            const target = canvas.createCanvas(Math.ceil(viewport.width), Math.ceil(viewport.height));
            const ctx = target.getContext('2d');
            await sheet.render({canvasContext:ctx, viewport}).promise;
            const pixels = ctx.getImageData(0,0,target.width,target.height).data;
            const boxes = colors.map(() => [Infinity,Infinity,-1,-1,0]);
            for (let p=0; p<pixels.length; p+=4) {
                const k = colors.indexOf((pixels[p]<<16) | (pixels[p+1]<<8) | pixels[p+2]);
                if (k < 0) continue;
                const x = (p/4)%target.width, y = Math.floor(p/4/target.width);
                const b = boxes[k];
                b[0] = Math.min(x,b[0]); b[1] = Math.min(y,b[1]);
                b[2] = Math.max(x,b[2]); b[3] = Math.max(y,b[3]); b[4]++;
            }
            await info.attach('drawing-boxes-' + label + '-' + (i+1), {body:Buffer.from(JSON.stringify(boxes)),contentType:'application/json'});
            for (const [index, region] of expected[i].entries()) {
                const [left,top,right,bottom,count] = boxes[index];
                if (!region) {
                    expect(count, 'unexpected color ' + colors[index].toString(16)).toBe(0);
                    continue;
                }
                const rect = [left-boxes[0][0], top-boxes[0][1], right-left+1, bottom-top+1];
                for (const [j,value] of rect.entries()) {
                    expect(Math.abs(value-region[j]), JSON.stringify({i,index,rect,region})).toBeLessThanOrEqual(2);
                }
                expect(count).toBeGreaterThanOrEqual((region[2]-2)*(region[3]-2));
            }
        }
    } finally {
        await task.destroy();
    }
}

test('Calc prints all worksheet pages from imported XLSX settings @ui', async ({request, page, printer}, info) => {
    test.setTimeout(120_000);
    const {id, token, user} = await uploadWorkbook(request, 'print-settings.xlsx');
    const pdf = await printWorksheet(page,printer,{id,token,user});
    await info.attach('imported-print-area',{body:Buffer.from(pdf),contentType:'application/pdf'});
    const pages = await readPrintedPages(pdf);
    const visible = Array.from({length:90},(_,i) => 'ID' + String(i+1).padStart(3,'0')).filter(id => id !== 'ID002');
    expect(pages.map(p => p.match(/ID[0-9]{3}/g) ?? [])).toEqual(
        [visible.slice(0,28),visible.slice(28,56),visible.slice(56,84),visible.slice(84)]);
    for (const p of pages) expect(p.match(/REPEAT/g)).toHaveLength(1);
    expect(pages[3]).toContain('7123');
    expect(pages[3]).toContain('LAST');
    expect(pages.join(' ')).not.toMatch(/OUTSIDE|HIDDEN_COL|AFTER|EXCLUDED/);
    if (!printer) {
        await expect(namedCell(page,'B2')).toHaveText('OUTSIDE');
        await expect(namedCell(page,'B4')).toHaveCount(0);
        await expect(namedCell(page,'C6')).toHaveCount(0);
        await namedCell(page,'B3').click();
        await page.keyboard.press('ArrowDown');
        await expect(namedCell(page,'B5')).toBeFocused();
        await page.keyboard.press('ArrowRight');
        await expect(namedCell(page,'D5')).toBeFocused();
    }
});

test('Calc prints all worksheet pages @ui', async ({request, page, printer}, info) => {
    test.setTimeout(120_000);
    const {id, token, user} = await createCalcDoc(request);
    const headers = {Authorization: 'Bearer ' + token};
    const url = API_BASE + '/documents/' + id;
    const {version,content} = (await (await request.get(url,{headers})).json()).data;
    const labels = Array.from({length: 90}, (_,i) => 'ID' + String(i+1).padStart(3,'0'));
    const sheet = content.sheets[0];
    sheet.cells = labels.map((value,row) => [{row,col:0},{value:{type:'Text',value}}]);
    content.sheets.push({...sheet,id:randomUUID(),name:'Other',cells:[
        [{row:0,col:0},{value:{type:'Number',value:7000}}],
        [{row:1,col:0},{value:{type:'Text',value:'EXCLUDED'}}]
    ]});
    sheet.cells.push([{row:89,col:1},{value:{type:'Number',value:-1}, formula:'=Other!A1+123'}]);
    const seed = await request.put(url,{headers,data:{expected_version:version,content}});
    expect(seed.ok()).toBeTruthy();
    const pdf = await printWorksheet(page,printer,{id,token,user});
    await info.attach('worksheet-pages',{body:Buffer.from(pdf),contentType:'application/pdf'});
    const pages = await readPrintedPages(pdf);
    expect(pages.map(p => p.match(/ID[0-9]{3}/g) ?? [])).toEqual(
        [labels.slice(0,29),labels.slice(29,58),labels.slice(58,87),labels.slice(87)]);
    expect(pages[3]).toContain('7123');
    expect(pages.join(' ')).not.toContain('EXCLUDED');
});

test.describe('Calc structural formula references @ui', () => {
    test.use({ viewport: { width: 1600, height: 1100 }, locale: 'en-US' });
    const scenarios = [
        { command: 'Insert row', direct: 'D4', total: 'E4', input: 'A2', first: 'A2', last: 'B3', sum: 17 },
        { command: 'Delete row', direct: 'D2', total: 'E2', input: '#REF!', first: 'A1', last: 'B1', sum: 7 },
        { command: 'Insert column', direct: 'E3', total: 'F3', input: 'B1', first: 'B1', last: 'C2', sum: 17 },
        { command: 'Delete column', direct: 'C3', total: 'D3', input: '#REF!', first: 'A1', last: 'A2', sum: 8 },
    ];

    for (const { command, direct, total, input, first, last, sum } of scenarios) {
        test(command + ' updates saved formulas, cached results and XLSX names', async ({ request, page }, testInfo) => {
            const fixture = await createCalcDoc(request);
            const headers = { Authorization: 'Bearer ' + fixture.token };
            const url = API_BASE + '/documents/' + fixture.id;
            const load = async () => {
                const response = await request.get(url, { headers });
                expect(response.ok()).toBeTruthy();
                return (await response.json()).data;
            };
            const { version, content } = await load();
            const sheet = content.sheets[0];
            const cell = (address: string, value: number, formula: string | null = null) =>
                [point(address), { value: { type: 'Number', value }, formula }];
            sheet.cells = [cell('A1', 7), cell('B1', 3), cell('A2', 2), cell('B2', 5),
                cell('D3', 8, '=A1+1'), cell('E3', 17, '=SUM(A1:B2)')];
            content.named_ranges = [
                { name: 'Input', sheet_id: sheet.id, start: point('A1'), end: point('A1') },
                { name: 'DataBlock', sheet_id: sheet.id, start: point('A1'), end: point('B2') },
            ];
            const seed = await request.put(url, { headers, data: { expected_version: version, content } });
            expect(seed.ok()).toBeTruthy();
            const seededVersion = (await seed.json()).data.version;

            await gotoCalc(page, fixture.id, fixture.token, fixture.user);
            await expect(namedCell(page, 'D3')).toHaveText('8');
            await expect(namedCell(page, 'E3')).toHaveText('17');
            await namedCell(page, 'A1').click();
            await page.getByRole('button', { name: command, exact: true }).first().click();
            await expect.poll(async () => (await load()).version).toBeGreaterThan(seededVersion);
            await expect(page.locator('.save-status')).toHaveText('Saved');
            await navigateCalc(page, 'reload');
            await expect(namedCell(page, direct)).toBeVisible();
            await namedCell(page, direct).click();
            const formulaBar = page.getByRole('textbox', { name: 'Formula', exact: true });
            const deleted = input === '#REF!';
            const directFormula = '=' + input + '+1';
            const sumFormula = '=SUM(' + first + ':' + last + ')';
            await expect.soft(formulaBar).toHaveValue(directFormula, { timeout: 1500 });
            await expect.soft(namedCell(page, direct)).toContainText(deleted ? '#REF!' : '8', { timeout: 1500 });
            await namedCell(page, total).click();
            await expect.soft(formulaBar).toHaveValue(sumFormula, { timeout: 1500 });
            await expect.soft(namedCell(page, total)).toHaveText(String(sum), { timeout: 1500 });

            const saved = (await load()).content;
            const persisted = (address: string) => {
                const { row, col } = point(address);
                return (saved.sheets[0].cells as SavedCell[]).find(([p]) => p.row === row && p.col === col)?.[1];
            };
            expect.soft(persisted(direct)).toMatchObject({ formula: directFormula,
                value: deleted ? { type: 'Error', value: '#REF!' } : { type: 'Number', value: 8 } });
            expect.soft(persisted(total)).toMatchObject({ formula: sumFormula, value: { type: 'Number', value: sum } });
            const name = (key: string) => saved.named_ranges.find((item: { name: string }) => item.name === key);
            expect.soft(name('Input')).toMatchObject(deleted ? { invalid_reference: true }
                : { sheet_id: sheet.id, start: point(input), end: point(input) });
            expect.soft(name('DataBlock')).toMatchObject({ sheet_id: sheet.id, start: point(first), end: point(last) });

            const output = await request.post(url + '/export/xlsx', { headers });
            expect(output.ok()).toBeTruthy();
            const bytes = await output.body();
            await testInfo.attach('exported workbook', {
                body: bytes, contentType: 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet',
            });
            const xlsx = readExportedSheet(bytes);
            expect.soft(xlsx.formulas[direct]).toEqual({ formula: directFormula.slice(1),
                cached: deleted ? '#REF!' : '8', type: deleted ? 'e' : 'n' });
            expect.soft(xlsx.formulas[total]).toEqual({ formula: sumFormula.slice(1), cached: String(sum), type: 'n' });
            const absolute = (address: string) => '$' + address[0] + '$' + address.slice(1);
            const qualified = "'" + sheet.name.replaceAll("'", "''") + "'!";
            expect.soft(xlsx.names.Input).toBe(qualified + (deleted ? '#REF!' : absolute(input)));
            expect.soft(xlsx.names.DataBlock).toBe(qualified + absolute(first) + ':' + absolute(last));
        });
    }
});

const workerFormula = '=SUM(B1:B20000)';

test.describe('Calc cross-sheet calculation @ui', () => {
    test.setTimeout(60_000);
    test.use({ viewport: { width: 1600, height: 1100 }, locale: 'en-US' });

    async function seed(request: APIRequestContext, worker: boolean) {
        const fixture = await createCalcDoc(request);
        const url = API_BASE + '/documents/' + fixture.id;
        const headers = { Authorization: 'Bearer ' + fixture.token };
        async function load() {
            const response = await request.get(url, { headers });
            expect(response.ok()).toBeTruthy();
            return (await response.json()).data;
        }
        const { version, content } = await load();
        const numeric = (address: string, value: number, formula: string | null = null) =>
            [point(address), { formula, value: { type: 'Number', value } }];
        const source = content.sheets[0];
        source.name = 'Data';
        source.cells = [numeric('A1', 7), numeric('B1', -1, '=A1+1')];
        const summary = { ...source, id: randomUUID(), name: 'Summary', cells: [numeric('A1', -1, '=Data!A1+1')] };
        if (worker) {
            // This sparse SUM exceeds the inline range budget. Its result confirms a real worker reply.
            summary.cells.push(numeric('B1', 4), numeric('C1', -1, workerFormula));
        }
        content.sheets.push(summary);
        const update = await request.put(url, { headers, data: { expected_version: version, content } });
        expect(update.ok()).toBeTruthy();
        return { fixture, load, headers, url, seededVersion: (await update.json()).data.version };
    }

    async function open(page: Page, fixture: CalcFixture, worker: boolean) {
        const ready = worker ? page.waitForEvent('worker', w => w.url().endsWith('/assets/calc-worker.js')) : undefined;
        await gotoCalc(page, fixture.id, fixture.token, fixture.user);
        await ready;
        await expect(namedCell(page, 'B1')).toHaveText('8');
    }

    async function switchSheet(page: Page, name: string) {
        await page.locator('.sheet-tabs').getByRole('button', { name, exact: true }).click();
        await expect(page.locator('.sheet-tab.active')).toHaveAccessibleName(name);
    }

    function savedCell(sheet: {cells: SavedCell[]}, address: string) {
        const { row, col } = point(address);
        return sheet.cells.find(([p]) => p.row === row && p.col === col)?.[1];
    }

    for (const worker of [false, true]) {
        test((worker ? 'real worker' : 'small workbook') + ' saves and exports the current reference after edits and row insertion',
            async ({ request, page }) => {
                const { fixture, load, seededVersion, headers, url } = await seed(request, worker);
                await open(page, fixture, worker);
                await switchSheet(page, 'Summary');
                if (worker) await expect(namedCell(page, 'C1')).toHaveText('4');
                await expect.soft(namedCell(page, 'A1')).toHaveText('8', { timeout: 2500 });
                let previousVersion = seededVersion;
                for (const address of ['A1', 'A2']) {
                    await switchSheet(page, 'Data');
                    if (address === 'A1') {
                        await enterCell(page, 'A1', '9');
                    } else {
                        await namedCell(page, 'A1').click();
                        await page.getByRole('button', { name: 'Insert row', exact: true }).first().click();
                    }
                    await expect(namedCell(page, 'B' + address.slice(1))).toHaveText('10');
                    await page.getByRole('button', { name: 'Save', exact: true }).click();
                    await expect.poll(async () => (await load()).version).toBeGreaterThan(previousVersion);
                    await expect(page.locator('.save-status')).toHaveText('Saved');
                    const saved = await load();
                    previousVersion = saved.version;
                    const formula = '=Data!' + address + '+1';
                    expect.soft(savedCell(saved.content.sheets[1], 'A1')).toMatchObject({
                        formula, value: { type: 'Number', value: 10 },
                    });
                    await switchSheet(page, 'Summary');
                    await expect.soft(namedCell(page, 'A1')).toHaveText('10', { timeout: 2500 });
                    await navigateCalc(page, 'reload');
                    await switchSheet(page, 'Summary');
                    if (worker) await expect(namedCell(page, 'C1')).toHaveText('4');
                    await namedCell(page, 'A1').click();
                    await expect(page.getByRole('textbox', { name: 'Formula', exact: true })).toHaveValue(formula);
                    await expect.soft(namedCell(page, 'A1')).toHaveText('10', { timeout: 2500 });
                    const response = await request.post(url + '/export/xlsx', { headers });
                    expect(response.ok()).toBeTruthy();
                    const xlsx = readExportedSheet(await response.body(), 2);
                    expect.soft(xlsx.formulas.A1).toEqual({ formula: formula.slice(1), cached: '10', type: 'n' });
                }
            });
    }

    test('real worker reports a cross-sheet cycle and recovers when the source becomes a number',
        async ({ page, request }) => {
            const { fixture, load, seededVersion } = await seed(request, true);
            await open(page, fixture, true);
            await namedCell(page, 'A1').click();
            await page.getByRole('textbox', { name: 'Formula', exact: true }).fill('=Summary!A1');
            await page.getByRole('button', { name: 'Apply formula', exact: true }).click();
            await page.getByRole('button', { name: 'Save', exact: true }).click();
            await expect.poll(async () => (await load()).version, { timeout: 8000 }).toBeGreaterThan(seededVersion);
            await expect(page.locator('.save-status')).toHaveText('Saved');
            const saved = await load();
            const cycle = /circular|cycle|#CIRC!/i;
            for (const [index, formula] of ['=Summary!A1', '=Data!A1+1'].entries()) {
                expect.soft(savedCell(saved.content.sheets[index], 'A1')).toMatchObject({
                    formula, value: { type: 'Error', value: expect.stringMatching(cycle) },
                });
            }
            await navigateCalc(page, 'reload');
            await switchSheet(page, 'Summary');
            await expect(namedCell(page, 'C1')).toHaveText('4');
            await expect.soft(namedCell(page, 'A1')).toHaveText(cycle, { timeout: 2500 });
            await switchSheet(page, 'Data');
            await expect.soft(namedCell(page, 'A1')).toHaveText(cycle, { timeout: 2500 });
            await enterCell(page, 'A1', '9');
            await expect(namedCell(page, 'B1')).toHaveText('10');
            await switchSheet(page, 'Summary');
            await expect.soft(namedCell(page, 'A1')).toHaveText('10', { timeout: 2500 });
        });
});

async function seedWorkerFormula(request: APIRequestContext, { id, token }: CalcFixture) {
    const url = `${API_BASE}/documents/${id}`;
    const headers = { Authorization: `Bearer ${token}` };
    const load = await request.get(url, { headers });
    expect(load.ok()).toBeTruthy();
    const { version, content } = (await load.json()).data;
    content.sheets[0].cells = [
        [{ row: 0, col: 0 }, { formula: workerFormula, value: { type: 'Number', value: -1 } }],
        [{ row: 0, col: 1 }, { formula: null, value: { type: 'Number', value: 2 } }],
    ];
    const saved = await request.put(url, { headers, data: { expected_version: version, content } });
    expect(saved.ok()).toBeTruthy();

    return async () => {
        const result = await request.get(url, { headers });
        expect(result.ok()).toBeTruthy();
        return (await result.json()).data.content.sheets[0].cells.map(([, cell]: [unknown, unknown]) => cell);
    };
}

test.describe('Calc formula worker @ui', () => {
    test('calculates a sparse range off-thread and saves the matching edited revision', async ({ page, request }) => {
        const fixture = await createCalcDoc(request);
        const persistedCells = await seedWorkerFormula(request, fixture);
        const worker = page.waitForEvent('worker', worker => worker.url().endsWith('/assets/calc-worker.js'));
        await gotoCalc(page, fixture.id, fixture.token, fixture.user);
        await worker;
        await expect(namedCell(page, 'A1')).toHaveText('2');
        await namedCell(page, 'B1').click();
        const formulaInput = page.getByRole('textbox', { name: 'Formula', exact: true });
        await expect(formulaInput).toHaveValue('2');
        await formulaInput.fill('7');
        await page.getByRole('button', { name: 'Apply formula', exact: true }).click();
        await expect(namedCell(page, 'B1')).toHaveText('7');
        await page.getByRole('button', { name: 'Save', exact: true }).click();
        await expect(namedCell(page, 'A1')).toHaveText('7');
        await expect.poll(persistedCells).toEqual([
            expect.objectContaining({ formula: workerFormula, value: { type: 'Number', value: 7 } }),
            expect.objectContaining({ formula: null, value: { type: 'Number', value: 7 } }),
        ]);
        const liveWorker = page.workers().find(worker => worker.url().endsWith('/assets/calc-worker.js'));
        expect(liveWorker).toBeDefined();
        const closed = liveWorker!.waitForEvent('close');
        await page.getByRole('link', { name: 'Dashboard', exact: true }).click();
        await expect(page).toHaveURL(/\/dashboard$/);
        await closed;
    });

    test('terminates superseded, cancelled and timed out workers and keeps formulas in a raw save', async ({ page, request }) => {
        const fixture = await createCalcDoc(request);
        const persistedCells = await seedWorkerFormula(request, fixture);
        await page.routeWebSocket('**/api/v1/ws/**', () => {});
        await page.clock.install();
        await page.addInitScript(() => {
            localStorage.setItem('locale', 'en');
            const post = Worker.prototype.postMessage;
            // Hold this page's calculation messages so cancellation is independent of CPU speed.
            const controls = window as Window & { holdCalculation?: boolean };
            controls.holdCalculation = true;
            Worker.prototype.postMessage = function (
                this: Worker, message: unknown, transfer?: Transferable[] | StructuredSerializeOptions,
            ) {
                if (Array.isArray(message) && message[1] instanceof Uint8Array && controls.holdCalculation) {
                    return;
                }
                Reflect.apply(post, this, [message, transfer ?? []]);
            };
        });
        const first = page.waitForEvent('worker', worker => worker.url().endsWith('/assets/calc-worker.js'));
        await gotoCalc(page, fixture.id, fixture.token, fixture.user);
        const firstClosed = (await first).waitForEvent('close');
        const replacement = page.waitForEvent('worker', worker => worker.url().endsWith('/assets/calc-worker.js'));
        await expect(namedCell(page, 'A1')).toHaveText(workerFormula);
        await namedCell(page, 'B1').click();
        const formulaInput = page.getByRole('textbox', { name: 'Formula', exact: true });
        await expect(formulaInput).toHaveValue('2');
        await formulaInput.fill('9');
        await page.getByRole('button', { name: 'Apply formula', exact: true }).click();
        await expect(namedCell(page, 'B1')).toHaveText('9');
        await firstClosed;
        const replacementClosed = (await replacement).waitForEvent('close');
        const put = page.waitForRequest(req => req.method() === 'PUT' && req.url() === `${API_BASE}/documents/${fixture.id}`);
        await page.getByRole('button', { name: 'Save', exact: true }).click();
        await page.getByRole('button', { name: 'Cancel calculation', exact: true }).click();
        await replacementClosed;
        await put;
        await expect(page.locator('.calc-formula-status')).toContainText('Calculation cancelled');
        await expect(namedCell(page, 'A1')).toHaveText(workerFormula);
        await expect.poll(persistedCells).toEqual([
            expect.objectContaining({ formula: workerFormula, value: { type: 'Empty' } }),
            expect.objectContaining({ formula: null, value: { type: 'Number', value: 9 } }),
        ]);

        const timedOut = page.waitForEvent('worker', worker => worker.url().endsWith('/assets/calc-worker.js'));
        await page.getByRole('button', { name: 'Recalculate formulas', exact: true }).click();
        const timedOutClosed = (await timedOut).waitForEvent('close');
        await page.clock.fastForward(10_001);
        await timedOutClosed;
        await expect(page.locator('.calc-formula-status')).toContainText('Formula calculation timed out');

        await page.evaluate(() => { Reflect.deleteProperty(window, 'holdCalculation'); });
        await page.getByRole('button', { name: 'Recalculate formulas', exact: true }).click();
        await expect(namedCell(page, 'A1')).toHaveText('9');
    });
});

/** Exercise physical pointer events rather than the selection or Fill buttons. */
async function dragBetween(source: Locator, destination: Locator) {
    await source.dragTo(destination, { steps: 12 });
}

async function dragFillHandle(page: Page, destination: string) {
    const handle = page.locator('.calc-fill-handle:visible');
    await expect(handle).toHaveCount(1);
    await dragBetween(handle, namedCell(page, destination));
}

/** Toolbar commands remain real buttons when moved into the overflow popover. */
async function clickToolbarAction(page: Page, name: string) {
    const action = page.getByRole('button', { name, exact: true });
    const more = page.getByRole('button', { name: /More tools \(/ });
    if (!await action.isVisible()) {
        await expect(more).toBeVisible();
        await more.click();
    }
    await expect(action).toBeVisible();
    await action.click();
    if (await more.isVisible() && await more.getAttribute('aria-expanded') === 'true') {
        await page.keyboard.press('Escape');
    }
}

async function expectReadableText(control: Locator) {
    const contrast = await control.evaluate(element => {
        const rgba = (value: string) => {
            const parts = value.match(/[\d.]+/g)!.map(Number);
            return [parts[0], parts[1], parts[2], parts[3] ?? 1];
        };
        const backgrounds: number[][] = [];
        for (let node: Element | null = element; node; node = node.parentElement) {
            backgrounds.push(rgba(getComputedStyle(node).backgroundColor));
        }
        const compose = (front: number[], back: number[]) => front.slice(0, 3)
            .map((channel, index) => channel * front[3] + back[index] * (1 - front[3]));
        let background = [255, 255, 255];
        for (const layer of backgrounds.reverse()) background = compose(layer, background);
        const foreground = compose(rgba(getComputedStyle(element).color), background);
        const luminance = (rgb: number[]) => rgb.map(channel => channel / 255)
            .map(channel => channel <= 0.04045 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4)
            .reduce((sum, channel, index) => sum + channel * [0.2126, 0.7152, 0.0722][index], 0);
        const levels = [luminance(foreground), luminance(background)].sort((a, b) => a - b);
        return (levels[1] + 0.05) / (levels[0] + 0.05);
    });
    expect(contrast, `${await control.getAttribute('aria-label') ?? 'Control'} text contrast`).toBeGreaterThanOrEqual(4.5);
}

test.describe('Calc page UI @ui', () => {
    let docId: string;
    let token: string;

    test.beforeEach(async ({ request, page }) => {
        const fixture = await createCalcDoc(request);
        docId = fixture.id;
        token = fixture.token;
        await gotoCalc(page, docId, token, fixture.user);
    });

    test('renders an empty spreadsheet grid', async ({ page }) => {
        await expect(page.locator('.sheet-grid')).toBeVisible();

        // Column headers A-Z (26 of them).
        const colHeaders = page.locator('.sheet-grid thead .col-header');
        await expect(colHeaders).toHaveCount(26);
        await expect(colHeaders.first()).toHaveText('A');
        await expect(colHeaders.nth(25)).toHaveText('Z');

        // 50 row headers in the body.
        const rowHeaders = page.locator('.sheet-grid tbody .row-header');
        await expect(rowHeaders).toHaveCount(50);
        await expect(rowHeaders.first()).toHaveText('1');
        await expect(rowHeaders.nth(49)).toHaveText('50');
    });

    test('jumps, edits and reopens distant cells with one bounded grid', async ({ page }) => {
        const jump = async (address: string) => {
            await page.getByRole('textbox', { name: 'Cell address or named range', exact: true }).fill(address);
            await page.getByRole('button', { name: 'Go to cell', exact: true }).click();
            await expect(namedCell(page, address)).toBeFocused();
            await expect(page.locator('.sheet-grid .cell-button')).toHaveCount(26 * 50);
        };
        await jump('Z50');
        await page.keyboard.press('ArrowRight');
        await expect(namedCell(page, 'AA50')).toBeFocused();
        await jump('AA60');
        await enterCell(page, 'AA60', '7');
        await jump('XFD1048576');
        await enterCell(page, 'XFD1048576', '42');
        await namedCell(page, 'XFD1048576').click();
        await page.keyboard.press('Control+z');
        await expect(namedCell(page, 'XFD1048576')).toHaveText('');
        await namedCell(page, 'XFD1048576').click();
        await page.keyboard.press('Control+y');
        await expect(namedCell(page, 'XFD1048576')).toHaveText('42');
        await page.getByRole('button', { name: 'Save', exact: true }).click();
        await expect(page.locator('.save-status')).toHaveText('Saved');
        await navigateCalc(page, 'reload');
        await expect(namedCell(page, 'A1')).toBeVisible();
        await jump('AA60');
        await expect(namedCell(page, 'AA60')).toHaveText('7');
        await jump('XFD1048576');
        await expect(namedCell(page, 'XFD1048576')).toHaveText('42');
    });

    test('single-click selects a cell and shows ref in status bar', async ({ page }) => {
        // (row=2, col=3) → D3
        await cellAt(page, 2, 3).click();

        await expect(page.locator('.cell.active')).toHaveCount(1);
        await expect(page.locator('.status-bar')).toContainText('Cell: D3');
    });

    test('mouse dragging selects a rectangle without changing its cell values', async ({ page }) => {
        await enterCell(page, 'A1', 'First');
        await enterCell(page, 'C3', 'Last');
        await dragBetween(namedCell(page, 'A1'), namedCell(page, 'C3'));

        await expect.poll(() => page.locator('.cell.active, .cell.selected').count()).toBe(9);
        await expect(page.getByRole('textbox', { name: 'Cell address or named range', exact: true })).toHaveValue('A1:C3');
        await expect(namedCell(page, 'A1')).toHaveText('First');
        await expect(namedCell(page, 'C3')).toHaveText('Last');
        await page.screenshot({ path: test.info().outputPath('calc-mouse-range.png') });
    });

    test('Shift-click extends a range and Control-click adds a separate cell', async ({ page }) => {
        await namedCell(page, 'A1').click();
        await namedCell(page, 'C3').click({ modifiers: ['Shift'] });
        await expect.poll(() => page.locator('.cell.active, .cell.selected').count()).toBe(9);

        await namedCell(page, 'A1').click();
        await namedCell(page, 'C3').click({ modifiers: ['Control'] });
        await expect(page.locator('.cell.active, .cell.selected').filter({ has: namedCell(page, 'A1') })).toHaveCount(1);
        await expect(page.locator('.cell.active, .cell.selected').filter({ has: namedCell(page, 'C3') })).toHaveCount(1);
        await expect.poll(() => page.locator('.cell.active, .cell.selected').count()).toBe(2);
    });

    test('the name box and formula bar follow the selected cell', async ({ page }) => {
        await enterCell(page, 'A2', 'Selected value');
        await namedCell(page, 'D4').click();
        await expect(page.getByRole('textbox', { name: 'Cell address or named range', exact: true })).toHaveValue('D4');
        await expect(page.getByRole('textbox', { name: 'Formula', exact: true })).toHaveValue('');
        await namedCell(page, 'A2').click();
        await expect(page.getByRole('textbox', { name: 'Cell address or named range', exact: true })).toHaveValue('A2');
        await expect(page.getByRole('textbox', { name: 'Formula', exact: true })).toHaveValue('Selected value');
    });

    test('dragging the fill handle repeats a value and format with one undo step and reload persistence', async ({ page, request }) => {
        await enterCell(page, 'A1', '5');
        await clickToolbarAction(page, 'Bold');
        await namedCell(page, 'A1').click();
        await dragFillHandle(page, 'A4');
        for (const name of ['A1', 'A2', 'A3', 'A4']) {
            await expect(namedCell(page, name)).toHaveText('5');
            await expect(namedCell(page, name).locator('xpath=ancestor::td[1]')).toHaveClass(/cell-bold/);
        }
        await page.screenshot({ path: test.info().outputPath('calc-drag-fill.png') });
        await page.keyboard.press('Control+z');
        await expect(namedCell(page, 'A1')).toHaveText('5');
        for (const name of ['A2', 'A3', 'A4']) {
            await expect(namedCell(page, name)).toHaveText('');
            await expect(namedCell(page, name).locator('xpath=ancestor::td[1]')).not.toHaveClass(/cell-bold/);
        }
        await namedCell(page, 'A1').click();
        await dragFillHandle(page, 'A4');
        await expect.poll(async () => {
            const response = await request.get(`${API_BASE}/documents/${docId}`, {
                headers: { Authorization: `Bearer ${token}` },
            });
            expect(response.ok()).toBeTruthy();
            const cells = (await response.json()).data.content.sheets[0].cells;
            return cells.find(([point]: [{ row: number; col: number }]) => point.row === 3 && point.col === 0)?.[1];
        }).toMatchObject({ value: { type: 'Number', value: 5 }, format: { bold: true } });

        await navigateCalc(page, 'reload');
        await expect(namedCell(page, 'A4')).toHaveText('5');
        await expect(namedCell(page, 'A4').locator('xpath=ancestor::td[1]')).toHaveClass(/cell-bold/);
    });

    test('dragging a two-cell numeric series extends it down and up', async ({ page }) => {
        await enterCell(page, 'A1', '1');
        await enterCell(page, 'A2', '2');
        await dragBetween(namedCell(page, 'A1'), namedCell(page, 'A2'));
        await expect.poll(() => page.locator('.cell.active, .cell.selected').count()).toBe(2);
        await dragFillHandle(page, 'A5');
        for (let row = 1; row <= 5; row++) await expect(namedCell(page, `A${row}`)).toHaveText(String(row));

        await enterCell(page, 'C3', '3');
        await enterCell(page, 'C4', '4');
        await dragBetween(namedCell(page, 'C3'), namedCell(page, 'C4'));
        await expect.poll(() => page.locator('.cell.active, .cell.selected').count()).toBe(2);
        await dragFillHandle(page, 'C1');
        for (let row = 1; row <= 4; row++) await expect(namedCell(page, `C${row}`)).toHaveText(String(row));
    });

    test('drag filling formulas adjusts relative references and preserves absolute ones', async ({ page, request }) => {
        await enterCell(page, 'A1', '1');
        await enterCell(page, 'A2', '2');
        await enterCell(page, 'A3', '3');
        await enterCell(page, 'D1', '10');
        await enterCell(page, 'B1', '=A1+$D$1', '11');
        await namedCell(page, 'B1').click();
        await dragFillHandle(page, 'B3');
        await expect(namedCell(page, 'B2')).toHaveText('12');
        await expect(namedCell(page, 'B3')).toHaveText('13');
        await namedCell(page, 'B3').click();
        await expect(page.getByRole('textbox', { name: 'Formula', exact: true })).toHaveValue('=A3+$D$1');
        await page.keyboard.press('Control+z');
        await expect(namedCell(page, 'B2')).toHaveText('');
        await expect(namedCell(page, 'B3')).toHaveText('');
        await expect(namedCell(page, 'B1')).toHaveText('11');
        await namedCell(page, 'B1').click();
        await dragFillHandle(page, 'B3');
        await expect.poll(async () => {
            const response = await request.get(`${API_BASE}/documents/${docId}`, {
                headers: { Authorization: `Bearer ${token}` },
            });
            const cells = (await response.json()).data.content.sheets[0].cells;
            return cells.find(([point]: [{ row: number; col: number }]) => point.row === 2 && point.col === 1)?.[1]?.formula;
        }).toBe('=A3+$D$1');
        await navigateCalc(page, 'reload');
        await expect(namedCell(page, 'B3')).toHaveText('13');
    });

    test('column and row headers select their complete ranges', async ({ page }) => {
        await page.locator('.col-header').nth(1).click();
        await expect.poll(() => page.locator('.cell.active, .cell.selected').count()).toBe(50);
        await expect(page.getByRole('textbox', { name: 'Cell address or named range', exact: true })).toHaveValue('B1:B50');
        await page.locator('tbody .row-header').nth(1).click();
        await expect.poll(() => page.locator('.cell.active, .cell.selected').count()).toBe(26);
        await expect(page.getByRole('textbox', { name: 'Cell address or named range', exact: true })).toHaveValue('A2:Z2');
    });

    test('header edge dragging resizes a column and row and saves their dimensions', async ({ page, request }) => {
        const column = page.locator('.col-header').first();
        const row = page.locator('tbody .row-header').first();
        const initialWidth = (await column.boundingBox())!.width;
        const initialHeight = (await row.boundingBox())!.height;
        const columnHandle = await page.locator('.calc-column-resize').first().boundingBox();
        expect(columnHandle).not.toBeNull();
        await page.mouse.move(columnHandle!.x + columnHandle!.width / 2, columnHandle!.y + columnHandle!.height / 2);
        await page.mouse.down();
        await page.mouse.move(columnHandle!.x + columnHandle!.width / 2 + 48, columnHandle!.y + columnHandle!.height / 2, { steps: 10 });
        await page.mouse.up();
        await expect.poll(async () => (await column.boundingBox())!.width).toBeCloseTo(initialWidth + 48, 0);
        const rowHandle = await page.locator('.calc-row-resize').first().boundingBox();
        expect(rowHandle).not.toBeNull();
        await page.mouse.move(rowHandle!.x + rowHandle!.width / 2, rowHandle!.y + rowHandle!.height / 2);
        await page.mouse.down();
        await page.mouse.move(rowHandle!.x + rowHandle!.width / 2, rowHandle!.y + rowHandle!.height / 2 + 20, { steps: 10 });
        await page.mouse.up();
        await expect.poll(async () => (await row.boundingBox())!.height).toBeCloseTo(initialHeight + 20, 0);
        await expect.poll(async () => {
            const response = await request.get(`${API_BASE}/documents/${docId}`, {
                headers: { Authorization: `Bearer ${token}` },
            });
            const sheet = (await response.json()).data.content.sheets[0];
            return [sheet.column_widths['0'], sheet.row_heights['0']];
        }).toEqual([initialWidth + 48, initialHeight + 20]);
        await navigateCalc(page, 'reload');
        await expect.poll(async () => (await column.boundingBox())?.width).toBeCloseTo(initialWidth + 48, 0);
        await expect.poll(async () => (await row.boundingBox())?.height).toBeCloseTo(initialHeight + 20, 0);
    });

    test('right-click opens cell commands for the clicked cell and Escape closes them', async ({ page }) => {
        await enterCell(page, 'A1', 'Context target');
        await namedCell(page, 'C3').click();
        await namedCell(page, 'A1').click({ button: 'right' });
        const menu = page.getByRole('menu');
        await expect(menu).toBeVisible();
        await expect(menu.getByRole('menuitem', { name: 'Copy', exact: true })).toBeVisible();
        await expect(menu.getByRole('menuitem', { name: 'Paste', exact: true })).toBeVisible();
        await expect(page.getByRole('textbox', { name: 'Cell address or named range', exact: true })).toHaveValue('A1');
        await expect(page.getByRole('textbox', { name: 'Formula', exact: true })).toHaveValue('Context target');
        await page.screenshot({ path: test.info().outputPath('calc-cell-context-menu.png') });
        await page.keyboard.press('Escape');
        await expect(menu).toBeHidden();
    });

    test('Calc clipboard events and print command use the live grid', async ({ page, browserName }, info) => {
        // Use an isolated transfer object so parallel runs never touch user clipboard data.
        const dispatch = (cell: string, kind: 'copy' | 'cut' | 'paste', plain = '') =>
            namedCell(page, cell).evaluate((node, {kind, plain}) => {
                const data = new DataTransfer();
                const event = new ClipboardEvent(kind, {clipboardData: data, bubbles: true, cancelable: true});
                if (plain) event.clipboardData!.setData('text/plain', plain);
                node.dispatchEvent(event);
                return {handled: event.defaultPrevented, text: event.clipboardData?.getData('text/plain'),
                        native: event.clipboardData?.getData('application/x-syntra-calc-cells+json')};
            }, {kind, plain});
        await namedCell(page,'A1').click();
        expect((await dispatch('A1','paste','Quarter\t12\nMay\t34')).handled).toBeTruthy();
        await expect(namedCell(page,'B2')).toHaveText('34');
        await namedCell(page,'A2').click();
        const copied = await dispatch('A2','copy');
        expect(copied.text).toBe('May');
        expect(copied.native).toBeTruthy();
        expect((await dispatch('A2','cut')).text).toBe('May');
        await expect(namedCell(page,'A2')).toHaveText('');
        await namedCell(page,'C2').click();
        await dispatch('C2','paste',copied.text);
        await expect(namedCell(page,'C2')).toHaveText('May');
        // Intercept only the OS dialog. Verify print media separately.
        await page.evaluate(() => { window.print = () => { document.body.dataset.printCommand = 'called'; }; });
        await page.getByRole('button',{ name:'File', exact:true }).click();
        await page.getByRole('menuitem',{ name:'Print', exact:true }).click();
        await expect(page.locator('body')).toHaveAttribute('data-print-command','called');
        await page.evaluate(() => window.dispatchEvent(new Event('beforeprint')));
        await page.emulateMedia({media:'print'});
        const printed = page.locator('.calc-print .sheet-page');
        await expect(printed).toBeVisible();
        await expect(printed).toContainText('May');
        await expect(namedCell(page,'C2')).toBeHidden();
        await page.evaluate(() => window.dispatchEvent(new Event('afterprint')));
        await page.emulateMedia({media:'screen'});
        await expect(namedCell(page,'C2')).toBeVisible();
        if (browserName === 'chromium') {
            const pdf = await page.pdf({preferCSSPageSize:true,printBackground:true});
            const pages = await readPrintedPages(pdf);
            expect(pages).toHaveLength(1);
            expect(pages[0]).toContain('Quarter');
            expect(pages[0]).toContain('May');
            await info.attach('printed grid',{body:pdf,contentType:'application/pdf'});
        }
    });

    test.describe('Isolated system clipboard @clipboard', () => {
        test.describe.configure({ mode: 'default' });
        test.beforeEach(async ({ browserName, context }) => {
            expect(process.env.DISPLAY).toBeTruthy();
            expect(process.env.DISPLAY).toBe(process.env.SYNTRA_CLIPBOARD_DISPLAY);
            if (browserName === 'chromium') {
                await context.grantPermissions(['clipboard-read', 'clipboard-write'], { origin: APP_BASE });
            }
        });
        // Verify against a different X11 client, not the application's JS cache.
        const readClipboard = () => execFileSync('xclip', ['-selection', 'clipboard', '-out'],
            { encoding: 'utf8', timeout: 5000 }).replace(/\r\n/g, '\n');
        const writeClipboard = (input: string) => execFileSync('xclip', ['-selection', 'clipboard', '-in'],
            { input, stdio: ['pipe', 'ignore', 'ignore'], timeout: 5000 });

        test('system clipboard supports table paste, range copy, cut and separate undo steps', async ({ page }) => {
            const table = 'alpha\t1\nbeta\t2';
            writeClipboard(table);
            await namedCell(page, 'A1').click();
            await page.keyboard.press('Control+v');
            for (const [name, value] of [['A1', 'alpha'], ['B1', '1'], ['A2', 'beta'], ['B2', '2']]) {
                await expect(namedCell(page, name)).toHaveText(value);
            }

            await dragBetween(namedCell(page, 'A1'), namedCell(page, 'B2'));
            writeClipboard('before copy');
            await page.keyboard.press('Control+c');
            await expect.poll(readClipboard).toBe(table);
            writeClipboard('before cut');
            await page.keyboard.press('Control+x');
            await expect.poll(readClipboard).toBe(table);
            for (const name of ['A1', 'B1', 'A2', 'B2']) await expect(namedCell(page, name)).toHaveText('');
            await namedCell(page, 'D1').click();
            await page.keyboard.press('Control+v');
            for (const [name, value] of [['D1', 'alpha'], ['E1', '1'], ['D2', 'beta'], ['E2', '2']]) {
                await expect(namedCell(page, name)).toHaveText(value);
            }

            await page.keyboard.press('Control+z');
            for (const name of ['D1', 'E1', 'D2', 'E2', 'A1', 'B1', 'A2', 'B2']) {
                await expect(namedCell(page, name)).toHaveText('');
            }
            await page.keyboard.press('Control+z');
            await expect(namedCell(page, 'A1')).toHaveText('alpha');
            await expect(namedCell(page, 'B2')).toHaveText('2');
            await expect(namedCell(page, 'D1')).toHaveText('');
        });

        test('Edit menu and overflow toolbar use the operating system clipboard', async ({ page }) => {
            await enterCell(page, 'A1', 'Menu source');
            await page.getByRole('button', { name: 'Edit', exact: true }).click();
            await page.getByRole('menuitem', { name: 'Copy', exact: true }).click();
            await expect.poll(readClipboard).toBe('Menu source');
            await namedCell(page, 'D4').click();
            await page.getByRole('button', { name: 'Edit', exact: true }).click();
            await page.getByRole('menuitem', { name: 'Paste', exact: true }).click();
            await expect(namedCell(page, 'D4')).toHaveText('Menu source');

            await enterCell(page, 'A2', 'Toolbar source');
            await clickToolbarAction(page, 'Copy selection');
            await expect.poll(readClipboard).toBe('Toolbar source');
            await namedCell(page, 'E6').click();
            await clickToolbarAction(page, 'Paste selection');
            await expect(namedCell(page, 'E6')).toHaveText('Toolbar source');
        });
    });

    test('font settings and underline survive Control+S from inline editing and reload', async ({ page, request }) => {
        await namedCell(page, 'A1').click();
        await page.getByRole('textbox', { name: 'Font family', exact: true }).fill('Arial');
        await page.getByRole('textbox', { name: 'Font size', exact: true }).fill('18');
        await clickToolbarAction(page, 'Underline');
        await namedCell(page, 'A1').dblclick();
        const editor = page.getByRole('textbox', { name: 'Edit A1', exact: true });
        await expect(editor).toBeFocused();
        await editor.fill('Saved via shortcut');
        await page.keyboard.press('Control+s');
        await expect(editor).toBeHidden();
        await expect(namedCell(page, 'A1')).toHaveText('Saved via shortcut');
        await expect.poll(async () => {
            const response = await request.get(`${API_BASE}/documents/${docId}`, {
                headers: { Authorization: `Bearer ${token}` },
            });
            expect(response.ok()).toBeTruthy();
            return (await response.json()).data.content.sheets[0].cells[0]?.[1];
        }).toMatchObject({ value: { value: 'Saved via shortcut' },
            format: { font_family: 'Arial', font_size: 18, underline: true } });
        await navigateCalc(page, 'reload');
        await expect(namedCell(page, 'A1')).toHaveText('Saved via shortcut');
        await expect(namedCell(page, 'A1').locator('xpath=ancestor::td[1]')).toHaveClass(/cell-underline/);
        await expect(page.getByRole('textbox', { name: 'Font family', exact: true })).toHaveValue('Arial');
        await expect(page.getByRole('textbox', { name: 'Font size', exact: true })).toHaveValue('18');
    });

    test('selecting a cell allows its formula editor to receive focus', async ({ page }) => {
        await cellAt(page, 1, 1).click();
        await page.getByRole('textbox', { name: 'Formula', exact: true }).focus();

        await expect
            .poll(async () => await page.evaluate(() => document.activeElement?.id ?? ''))
            .toBe('calc-formula-input');
    });

    test('formula editing commits the selected cell and advances on Enter', async ({ page }) => {
        await cellAt(page, 0, 0).click();

        await page.getByRole('textbox', { name: 'Formula', exact: true }).fill('5');

        const formula = page.locator('#calc-formula-input');
        await expect(formula).toHaveValue('5');

        await page.keyboard.press('Enter');

        // Cell A1 shows the committed value...
        await expect(cellAt(page, 0, 0)).toHaveText('5');
        // ...and the active cell has moved down to A2.
        await expect(page.locator('.status-bar')).toContainText('Cell: A2');
    });

    test('double-click edits a cell inline and Enter commits into the next row', async ({ page }) => {
        await cellAt(page, 0, 0).dblclick();
        const editor = page.getByRole('textbox', { name: 'Edit A1', exact: true });
        await expect(editor).toBeVisible();
        await expect(editor).toBeFocused();
        await editor.fill('12');
        await editor.press('Enter');

        await expect(editor).toBeHidden();
        await expect(cellAt(page, 0, 0)).toHaveText('12');
        await expect(page.locator('.status-bar')).toContainText('Cell: A2');
    });

    test('Escape cancels inline edits and restores the committed value', async ({ page }) => {
        await cellAt(page, 0, 0).click();
        await page.getByRole('textbox', { name: 'Formula', exact: true }).fill('Original');
        await page.getByRole('button', { name: 'Apply formula', exact: true }).click();
        await cellAt(page, 0, 0).dblclick();
        const editor = page.getByRole('textbox', { name: 'Edit A1', exact: true });
        await expect(editor).toHaveValue('Original');
        await editor.fill('Discarded');
        await editor.press('Escape');

        await expect(editor).toBeHidden();
        await expect(cellAt(page, 0, 0)).toHaveText('Original');
        await expect(page.getByRole('textbox', { name: 'Formula', exact: true })).toHaveValue('Original');
        await expect(page.locator('.status-bar')).toContainText('Cell: A1');
    });

    test('F2 opens inline editing for the active cell', async ({ page }) => {
        await cellAt(page, 0, 0).click();
        await page.keyboard.press('F2');
        const editor = page.getByRole('textbox', { name: 'Edit A1', exact: true });
        await expect(editor).toBeVisible();
        await expect(editor).toBeFocused();
        await editor.fill('Keyboard edit');
        await editor.press('Enter');

        await expect(cellAt(page, 0, 0)).toHaveText('Keyboard edit');
        await expect(page.locator('.status-bar')).toContainText('Cell: A2');
    });

    test('Tab commits inline editing and moves to the next column', async ({ page }) => {
        await cellAt(page, 0, 0).dblclick();
        const editor = page.getByRole('textbox', { name: 'Edit A1', exact: true });
        await expect(editor).toBeFocused();
        await editor.fill('Across');
        await editor.press('Tab');

        await expect(editor).toBeHidden();
        await expect(cellAt(page, 0, 0)).toHaveText('Across');
        await expect(page.locator('.status-bar')).toContainText('Cell: B1');
        await expect(cellAt(page, 0, 1)).toBeFocused();
        await page.keyboard.press('Shift+Tab');
        await expect(page.locator('.status-bar')).toContainText('Cell: A1');
    });

    test('clicking another cell commits the inline draft into its original cell', async ({ page }) => {
        await cellAt(page, 0, 0).dblclick();
        const editor = page.getByRole('textbox', { name: 'Edit A1', exact: true });
        await expect(editor).toBeFocused();
        await editor.fill('Committed on blur');
        await cellAt(page, 1, 1).click();

        await expect(editor).toBeHidden();
        await expect(cellAt(page, 0, 0)).toHaveText('Committed on blur');
        await expect(cellAt(page, 1, 1)).toHaveText('');
        await expect(page.locator('.status-bar')).toContainText('Cell: B2');
    });

    test('typing on a selected cell starts inline editing with the typed character', async ({ page }) => {
        await cellAt(page, 0, 0).click();
        await page.getByRole('textbox', { name: 'Formula', exact: true }).fill('Old value');
        await page.getByRole('button', { name: 'Apply formula', exact: true }).click();
        await cellAt(page, 0, 0).click();
        await page.keyboard.press('x');
        const editor = page.getByRole('textbox', { name: 'Edit A1', exact: true });
        await expect(editor).toBeFocused();
        await expect(editor).toHaveValue('x');
        await page.keyboard.type('yz');
        await expect(editor).toHaveValue('xyz');
        await editor.press('Enter');

        await expect(cellAt(page, 0, 0)).toHaveText('xyz');
        await expect(page.locator('.status-bar')).toContainText('Cell: A2');
    });

    test('rapid typing preserves every character before inline focus settles', async ({ page }) => {
        await cellAt(page, 0, 0).click();
        await page.keyboard.type('rapid');
        await page.keyboard.press('Enter');

        await expect(page.getByRole('textbox', { name: 'Edit A1', exact: true })).toBeHidden();
        await expect(cellAt(page, 0, 0)).toHaveText('rapid');
        await expect(page.locator('.status-bar')).toContainText('Cell: A2');
    });

    test('numeric validation keeps an invalid inline draft editable without saving it', async ({ page, request }) => {
        const savedSheet = async () => {
            const response = await request.get(`${API_BASE}/documents/${docId}`, {
                headers: { Authorization: `Bearer ${token}` },
            });
            expect(response.ok()).toBeTruthy();
            return (await response.json()).data.content.sheets[0];
        };
        await cellAt(page, 0, 0).click();
        await page.getByRole('button', { name: 'Tools', exact: true }).click();
        await page.getByRole('menuitem', { name: 'Data tools', exact: true }).click();
        await page.getByRole('button', { name: 'Validate numbers only', exact: true }).click();
        await expect.poll(async () => (await savedSheet()).data_validations.length).toBe(1);
        await page.getByRole('button', { name: 'Tools', exact: true }).click();
        await page.getByRole('menuitem', { name: 'Data tools', exact: true }).click();

        await cellAt(page, 0, 0).dblclick();
        const editor = page.getByRole('textbox', { name: 'Edit A1', exact: true });
        await expect(editor).toBeFocused();
        await editor.fill('invalid');
        await editor.press('Enter');
        await expect(editor).toBeVisible();
        await expect(editor).toBeFocused();
        await expect(editor).toHaveValue('invalid');
        await expect(page.locator('.status-bar')).toContainText('Cell: A1');
        expect((await savedSheet()).cells).toEqual([]);
        await editor.press('Escape');
        await expect(editor).toBeHidden();
        await expect(cellAt(page, 0, 0)).toHaveText('');
        await expect(page.getByRole('textbox', { name: 'Formula', exact: true })).toHaveValue('');

        await cellAt(page, 0, 0).dblclick();
        await expect(editor).toBeFocused();
        await editor.fill('42');
        await editor.press('Enter');
        await expect(editor).toBeHidden();
        await expect(cellAt(page, 0, 0)).toHaveText('42');
        await expect(page.locator('.status-bar')).toContainText('Cell: A2');
        await expect.poll(async () => (await savedSheet()).cells[0]?.[1]?.value?.value).toBe(42);
    });

    test('text fields and menus stay readable in light and dark themes', async ({ page }) => {
        for (const theme of ['light', 'dark']) {
            const currentTheme = await page.locator('html').getAttribute('data-theme') ?? 'light';
            if (currentTheme !== theme) {
                await page.getByRole('button', { name: 'Toggle dark mode', exact: true }).click();
            }
            await expect.poll(async () => await page.locator('html').getAttribute('data-theme') ?? 'light').toBe(theme);
            await expect(page.locator('.sheet-grid')).toBeVisible();
            await expectReadableText(page.getByRole('textbox', { name: 'Formula', exact: true }));
            await expectReadableText(page.getByRole('textbox', { name: 'Font family', exact: true }));
            await cellAt(page, 0, 0).dblclick();
            const editor = page.getByRole('textbox', { name: 'Edit A1', exact: true });
            await expect(editor).toBeVisible();
            await expectReadableText(editor);
            await page.screenshot({ path: test.info().outputPath(`calc-${theme}-inline.png`) });
            await editor.press('Escape');
            await page.getByRole('button', { name: 'View', exact: true }).click();
            const selectionTools = page.getByRole('menuitem', { name: 'Selection tools', exact: true });
            await expect(selectionTools).toBeVisible();
            await expectReadableText(selectionTools);
            await page.screenshot({ path: test.info().outputPath(`calc-${theme}-menu.png`) });
            await page.keyboard.press('Escape');
        }
    });

    test('Fill down extends the anchor value through a selected range', async ({ page }) => {
        await cellAt(page, 0, 0).click();
        await page.getByRole('textbox', { name: 'Formula', exact: true }).fill('7');
        await page.getByRole('button', { name: 'Apply formula', exact: true }).click();
        await page.getByRole('button', { name: 'View', exact: true }).click();
        await page.getByRole('menuitem', { name: 'Selection tools', exact: true }).click();
        await page.getByRole('textbox', { name: 'Selection range', exact: true }).fill('A1:A3');
        await page.getByRole('button', { name: 'Select range', exact: true }).click();
        await clickToolbarAction(page, 'Fill down');

        await expect(cellAt(page, 0, 0)).toHaveText('7');
        await expect(cellAt(page, 1, 0)).toHaveText('7');
        await expect(cellAt(page, 2, 0)).toHaveText('7');
    });

    test('Add cells to selection retains a non-contiguous selection', async ({ page }) => {
        await cellAt(page, 0, 0).click();
        await page.getByRole('button', { name: 'View', exact: true }).click();
        await page.getByRole('menuitem', { name: 'Selection tools', exact: true }).click();
        await page.getByRole('checkbox', { name: 'Add cells to selection', exact: true }).check();
        await cellAt(page, 2, 2).click();

        // C3 became the active cell while additive selection was enabled; A1 stays in the
        // extra-selection set. The visual contract is that both cells render
        // as part of the selection (active or selected).
        await expect(page.locator('.status-bar')).toContainText('Cell: C3');
        const highlighted = page.locator('.cell.active, .cell.selected');
        // At minimum: the new active (C3) plus the original anchor (A1).
        await expect.poll(() => highlighted.count()).toBeGreaterThanOrEqual(2);
    });

    test('Extend selection highlights the rectangle from the anchor', async ({ page }) => {
        await cellAt(page, 0, 0).click();
        // (row=2, col=1) → B3. Selection rect is A1..B3 → 3 rows × 2 cols = 6 cells.
        await page.getByRole('button', { name: 'View', exact: true }).click();
        await page.getByRole('menuitem', { name: 'Selection tools', exact: true }).click();
        await page.getByRole('checkbox', { name: 'Extend selection', exact: true }).check();
        await cellAt(page, 2, 1).click();

        const highlighted = page.locator('.cell.active, .cell.selected');
        await expect.poll(() => highlighted.count()).toBeGreaterThanOrEqual(6);
    });

    test('arrow keys move the active cell', async ({ page }) => {
        await cellAt(page, 0, 0).click();

        await page.keyboard.press('ArrowDown');
        await page.keyboard.press('ArrowDown');

        await expect(page.locator('.status-bar')).toContainText('Cell: A3');
    });

    test('Shift+Arrow selects a rectangle and Delete clears every selected value', async ({ page }) => {
        for (const [row, col, value] of [[0, 0, 'A'], [0, 1, 'B'], [1, 0, 'C'], [1, 1, 'D']] as const) {
            await cellAt(page, row, col).click();
            await page.getByRole('textbox', { name: 'Formula', exact: true }).fill(value);
            await page.getByRole('button', { name: 'Apply formula', exact: true }).click();
            await expect(cellAt(page, row, col)).toHaveText(value);
        }
        await cellAt(page, 0, 0).click();
        await page.keyboard.press('Shift+ArrowRight');
        await page.keyboard.press('Shift+ArrowDown');
        await expect.poll(() => page.locator('.cell.active, .cell.selected').count()).toBeGreaterThanOrEqual(4);
        await page.keyboard.press('Delete');

        for (const [row, col] of [[0, 0], [0, 1], [1, 0], [1, 1]]) {
            await expect(cellAt(page, row, col)).toHaveText('');
        }

        for (const clearKey of ['Delete', 'Backspace']) {
            for (const [name, value] of [['A1', 'A'], ['B1', 'B'], ['A2', 'C'], ['B2', 'D']]) {
                await enterCell(page, name, value);
            }
            await namedCell(page, 'A1').click();
            await expect(namedCell(page, 'A1')).toBeFocused();
            // One browser task keeps DOM focus on A1 while the logical active
            // cell moves to B2, then clears before deferred focus can catch up.
            await namedCell(page, 'A1').evaluate((element, clearKey) => {
                for (const key of ['ArrowRight', 'ArrowDown', clearKey]) {
                    element.dispatchEvent(new KeyboardEvent('keydown', {
                        key, shiftKey: key.startsWith('Arrow'), bubbles: true, cancelable: true,
                    }));
                }
            }, clearKey);
            await expect.poll(() => page.locator('.cell.active, .cell.selected').count()).toBe(4);
            await expect(page.getByRole('textbox', { name: 'Cell address or named range', exact: true })).toHaveValue('A1:B2');
            for (const name of ['A1', 'B1', 'A2', 'B2']) {
                await expect(namedCell(page, name)).toHaveText('');
            }

            await enterCell(page, 'A1', 'Extra');
            await enterCell(page, 'C3', 'Separate');
            await namedCell(page, 'A1').click();
            await namedCell(page, 'C3').click({ modifiers: ['Control'] });
            await expect.poll(() => page.locator('.cell.active, .cell.selected').count()).toBe(2);
            // A1 is only in the additive selection; C3 is the active range.
            await namedCell(page, 'A1').focus();
            await expect(page.getByRole('textbox', { name: 'Cell address or named range', exact: true })).toHaveValue('C3');
            await page.keyboard.press(clearKey);
            await expect(namedCell(page, 'A1')).toHaveText('');
            await expect(namedCell(page, 'C3')).toHaveText('');
            await expect.poll(() => page.locator('.cell.active, .cell.selected').count()).toBe(2);

            // A genuinely different focused cell still becomes the clear
            // target rather than deleting the previous selection.
            await enterCell(page, 'D4', 'Outside');
            await enterCell(page, 'A1', 'Retained');
            await namedCell(page, 'D4').focus();
            await page.keyboard.press(clearKey);
            await expect(namedCell(page, 'D4')).toHaveText('');
            await expect(namedCell(page, 'A1')).toHaveText('Retained');
            await expect(page.getByRole('textbox', { name: 'Cell address or named range', exact: true })).toHaveValue('D4');
        }

        for (const moveSelection of [false, true]) {
            await enterCell(page, 'D4', 'Timer source');
            await namedCell(page, 'D4').click();
            // Hold just the next Calc-owned 20ms focus callback. The user can
            // then move focus before that exact old callback is released.
            await page.evaluate(() => {
                const original = window.setTimeout;
                const native = original.bind(window);
                let held: (() => void) | undefined;
                const state = {
                    armed: true,
                    get held() { return held !== undefined; },
                    fire() {
                        const callback = held;
                        held = undefined;
                        callback?.();
                    },
                    restore() {
                        window.setTimeout = original;
                        this.fire();
                        Reflect.deleteProperty(window, '__calcHeldFocusTimer');
                    },
                };
                window.setTimeout = ((handler: TimerHandler, delay?: number, ...args: unknown[]) => {
                    if (state.armed && delay === 20 && typeof handler === 'function') {
                        state.armed = false;
                        held = () => handler(...args);
                        return native(() => {}, 0);
                    }
                    return native(handler, delay, ...args);
                }) as typeof window.setTimeout;
                Reflect.set(window, '__calcHeldFocusTimer', state);
            });
            try {
                await page.keyboard.press('Delete');
                await page.waitForFunction(() => Reflect.get(window, '__calcHeldFocusTimer').held);
                if (moveSelection) await namedCell(page, 'A1').click();
                const formula = page.getByRole('textbox', { name: 'Formula', exact: true });
                await formula.click();
                await formula.pressSequentially('typed');
                const draft = moveSelection ? 'Retainedtyped' : 'typed';
                await expect(formula).toHaveValue(draft);
                await page.evaluate(async () => {
                    Reflect.get(window, '__calcHeldFocusTimer').fire();
                    // Drain the released future and its host commit, rather
                    // than waiting an arbitrary time for the race to pass.
                    await new Promise<void>(resolve => requestAnimationFrame(() => resolve()));
                });
                await expect(formula).toBeFocused();
                await expect(formula).toHaveValue(draft);
                await formula.press('Escape');
                await expect(formula).toHaveValue(moveSelection ? 'Retained' : '');
                await expect(namedCell(page, 'D4')).toHaveText('');
                await expect(namedCell(page, 'A1')).toHaveText('Retained');
            } finally {
                await page.evaluate(() => Reflect.get(window, '__calcHeldFocusTimer')?.restore());
            }
        }
    });

    test('ArrowRight skips the full width of a merged cell', async ({ page }) => {
        await page.getByRole('button', { name: 'View', exact: true }).click();
        await page.getByRole('menuitem', { name: 'Selection tools', exact: true }).click();
        await page.getByRole('textbox', { name: 'Selection range', exact: true }).fill('A1:B2');
        await page.getByRole('button', { name: 'Select range', exact: true }).click();
        await clickToolbarAction(page, 'Merge cells');
        await expect(page.locator('.cell.active')).toHaveAttribute('colspan', '2');
        await page.getByRole('button', { name: 'A1', exact: true }).click();
        await page.keyboard.press('ArrowRight');

        await expect(page.locator('.status-bar')).toContainText('Cell: C1');
        await expect(page.getByRole('button', { name: 'C1', exact: true })).toBeFocused();
    });

    test('adding and renaming sheets preserves their saved identities', async ({ page, request }) => {
        const savedSheets = async () => {
            const response = await request.get(`${API_BASE}/documents/${docId}`, {
                headers: { Authorization: `Bearer ${token}` },
            });
            expect(response.ok()).toBeTruthy();
            return (await response.json()).data.content.sheets as { id: string; name: string }[];
        };
        await page.getByRole('button', { name: 'View', exact: true }).click();
        await page.getByRole('menuitem', { name: 'Sheet tools', exact: true }).click();
        const name = page.getByRole('textbox', { name: 'Sheet name', exact: true });
        await expect(name).toHaveValue('Sheet1');
        const initialId = (await savedSheets())[0].id;

        await page.getByRole('button', { name: 'Add sheet', exact: true }).click();
        await expect(page.locator('.sheet-tab.active')).toHaveAccessibleName('Sheet2');
        await expect(name).toHaveValue('Sheet2');
        await expect.poll(async () => (await savedSheets()).length).toBe(2);
        const firstIds = (await savedSheets()).map(sheet => sheet.id);
        expect(firstIds[0]).toBe(initialId);
        expect(firstIds[1]).toMatch(/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i);

        await name.fill('Forecast');
        await page.getByRole('button', { name: 'Rename sheet', exact: true }).click();
        await expect(page.locator('.sheet-tab.active')).toHaveAccessibleName('Forecast');
        await page.getByRole('button', { name: 'Sheet1', exact: true }).click();
        await expect(name).toHaveValue('Sheet1');
        await page.getByRole('button', { name: 'Forecast', exact: true }).click();
        await expect(name).toHaveValue('Forecast');
        await page.getByRole('button', { name: 'Add sheet', exact: true }).click();
        await expect(page.locator('.sheet-tab.active')).toHaveAccessibleName('Sheet3');
        await expect(name).toHaveValue('Sheet3');

        await expect.poll(async () => (await savedSheets()).map(sheet => sheet.name))
            .toEqual(['Sheet1', 'Forecast', 'Sheet3']);
        const finalIds = (await savedSheets()).map(sheet => sheet.id);
        expect(finalIds.slice(0, 2)).toEqual(firstIds);
        expect(new Set(finalIds).size).toBe(3);
    });

    test('Escape clears editing state', async ({ page, request }) => {
        await cellAt(page, 0, 0).click();
        await page.getByRole('textbox', { name: 'Formula', exact: true }).focus();
        await page.keyboard.type('xyz');
        await page.keyboard.press('Escape');

        // Formula bar should be restored to the cell's original (empty) value.
        await expect(page.locator('#calc-formula-input')).toHaveValue('');
        // And the cell should still display nothing.
        await expect(cellAt(page, 0, 0)).toHaveText('');

        // Keep input and Escape in one browser task so no render can commit
        // the draft before cancellation restores the last rendered value.
        const formula = page.getByRole('textbox', { name: 'Formula', exact: true });
        await formula.focus();
        await expect(formula).toBeFocused();
        await formula.evaluate(element => {
            const input = element as HTMLInputElement;
            input.value = 'xyz';
            input.dispatchEvent(new InputEvent('input', {
                data: 'xyz', inputType: 'insertText', bubbles: true, cancelable: true,
            }));
            input.dispatchEvent(new KeyboardEvent('keydown', {
                key: 'Escape', code: 'Escape', bubbles: true, cancelable: true,
            }));
        });
        await expect(formula).toHaveValue('');
        await expect(cellAt(page, 0, 0)).toHaveText('');
        const response = await request.get(`${API_BASE}/documents/${docId}`, {
            headers: { Authorization: `Bearer ${token}` },
        });
        expect(response.ok()).toBeTruthy();
        expect((await response.json()).data.content.sheets[0].cells).toEqual([]);
    });

    test('clicking f(x) prepends = and focuses the formula bar', async ({ page }) => {
        await cellAt(page, 0, 0).click();
        await page.locator('.formula-icon').click();

        await expect(page.locator('#calc-formula-input')).toHaveValue('=');
        const focusedId = await page.evaluate(() => document.activeElement?.id);
        expect(focusedId).toBe('calc-formula-input');
    });

    test('clicking f(x) when formula already starts with = leaves value unchanged', async ({ page }) => {
        await cellAt(page, 0, 0).click();
        await page.getByRole('textbox', { name: 'Formula', exact: true }).focus();
        await page.keyboard.type('=SUM(A1:A3)');
        await page.locator('.formula-icon').click();

        await expect(page.locator('#calc-formula-input')).toHaveValue('=SUM(A1:A3)');
    });

    test('saves values, formatting and merged ranges and restores them on reload', async ({ page, request }) => {
        await cellAt(page, 0, 0).click();
        await page.getByRole('textbox', { name: 'Formula', exact: true }).fill('42');
        await page.getByRole('button', { name: 'Apply formula', exact: true }).click();
        await clickToolbarAction(page, 'Bold');
        await page.getByRole('button', { name: 'View', exact: true }).click();
        await page.getByRole('menuitem', { name: 'Selection tools', exact: true }).click();
        await page.getByRole('textbox', { name: 'Selection range', exact: true }).fill('A1:B2');
        await page.getByRole('button', { name: 'Select range', exact: true }).click();
        await clickToolbarAction(page, 'Merge cells');

        await expect(page.locator('.cell.active')).toHaveAttribute('rowspan', '2');
        await expect(page.locator('.cell.active')).toHaveAttribute('colspan', '2');
        await expect.poll(async () => {
            const response = await request.get(`${API_BASE}/documents/${docId}`, {
                headers: { Authorization: `Bearer ${token}` },
            });
            const body = await response.json();
            const sheet = body.data?.content?.sheets?.[0];
            return {
                value: sheet?.cells?.[0]?.[1]?.value?.value,
                bold: sheet?.cells?.[0]?.[1]?.format?.bold,
                merged: sheet?.merged_cells?.length,
            };
        }, { timeout: 15000 }).toEqual({ value: 42, bold: true, merged: 1 });

        await navigateCalc(page, 'reload');
        await expect(cellAt(page, 0, 0)).toHaveText('42');
        await expect(page.locator('.cell.active')).toHaveClass(/cell-bold/);
        await expect(page.locator('.cell.active')).toHaveAttribute('colspan', '2');
    });
});

for (const [stage, asset, status, contentType, body, error] of [
    ['module import', 'syntra_frontend.js', 200, 'application/javascript', 'export {', 'SyntaxError'],
    ['WASM request', 'syntra_frontend_bg.wasm', 503, 'text/plain', 'unavailable', 'HTTP 503'],
    ['WASM initialization', 'syntra_frontend_bg.wasm', 200, 'application/wasm', 'truncated', 'CompileError'],
    ['application launch', 'syntra_frontend.js', 200, 'application/javascript',
        'export default function init() {} export function start() {throw Error("mount failed")}', 'mount failed'],
] as const) {
    test('Calc identifies WASM startup failure during ' + stage + ' @ui', async ({request, page}, info) => {
        const {id, token, user} = await createCalcDoc(request);
        // A failed second navigation must not reuse the first sheet's timings.
        const reload = stage === 'application launch';
        if (reload) await gotoCalc(page, id, token, user);
        await page.route('**/assets/' + asset, route => route.fulfill({status, contentType, body}));
        const opening = reload ? navigateCalc(page, 'reload') : gotoCalc(page, id, token, user);
        await expect(opening).rejects.toThrow('Calc startup failed during ' + stage);
        await expect(page.getByRole('alert')).toContainText('Unable to load Syntra Office');
        const attachment = info.attachments.find(a => a.name === 'calc-startup');
        const diagnostic = JSON.parse(attachment!.body!.toString());
        expect(diagnostic).toMatchObject({ready:false, phase:stage, navigation:reload ? 2 : 1,
            navigationType:reload ? 'reload' : 'navigate', timeoutMs:info.timeout});
        expect(diagnostic.remainingAtStartMs).toBeGreaterThan(0);
        expect(diagnostic.elapsedBeforeMs + diagnostic.remainingAtStartMs).toBeCloseTo(info.timeout);
        const failed = diagnostic.stages.at(-1);
        expect(failed).toMatchObject({name:'failed', error:expect.any(String)});
        expect(diagnostic.stages.at(-2).name).toBe(stage);
        expect(diagnostic.failure).toMatchObject({phase:stage, navigation:diagnostic.navigation, exception:failed.error});
        expect(JSON.parse(info.annotations.find(a => a.type === 'calc-startup')!.description!)).toEqual(diagnostic.failure);
        expect(failed.ms).toBeGreaterThanOrEqual(diagnostic.stages.at(-2).ms);
        expect(diagnostic.requests['/assets/' + asset].status).toBe(status);
        expect(diagnostic.errors.join(' ')).toContain(error);
    });
}

test('Calc identifies WASM startup failure during transport before headers @ui', async ({request,page},info) => {
    const {id, token, user} = await createCalcDoc(request);
    const wasm = '/assets/syntra_frontend_bg.wasm';
    await page.route('**' + wasm, route => route.abort('failed'));
    await expect(gotoCalc(page, id, token, user)).rejects.toThrow('Calc startup failed during WASM request');
    const diagnostic = JSON.parse(info.attachments.find(a => a.name === 'calc-startup')!.body!.toString());
    expect(diagnostic.requests[wasm].failure).toBeTruthy();
    expect(diagnostic.requests[wasm].status).toBeUndefined();
    expect(diagnostic.failure).toMatchObject({status:null, networkError:diagnostic.requests[wasm].failure,
        afterHeadersMs:null, afterEndMs:null, finished:false});
    expect(diagnostic.stages.map((mark:{name:string}) => mark.name)).toEqual(['module import','WASM request','failed']);
    expect(diagnostic.stages.at(-1).error).toBe('TypeError');
});

for (const interrupt of [true,false]) {
    const scenario = interrupt ? 'during a partial transfer' : 'before a successful transfer ends';
    test('Calc identifies WASM startup failure after headers ' + scenario + ' @ui', async ({request,page},info) => {
        const {id, token, user} = await createCalcDoc(request);
        const wasm = '/assets/syntra_frontend_bg.wasm';
        // Start with a valid module header. In the completed case the last
        // three bytes are a valid empty custom section.
        let stream: ServerResponse | undefined;
        const server = createServer((req, res) => {
            if (req.url !== wasm) return res.writeHead(404).end();
            stream = res;
            res.writeHead(200, {'Content-Type':'application/wasm', 'Content-Length':11,
                'Access-Control-Allow-Origin':'*', 'Timing-Allow-Origin':'*'});
            res.write(Buffer.from([0,97,115,109,1,0,0,0]));
        });
        await new Promise<void>((ready,reject) => {
            server.once('error',reject);
            server.listen(0,'127.0.0.1',ready);
        });
        try {
            const address = server.address();
            if (!address || typeof address === 'string') throw Error('Missing WASM test listener');
            await page.route('**'+wasm, route => route.continue({url:'http://127.0.0.1:'+address.port+wasm}));
            if (!interrupt) {
                // Inject a loader error while still draining the HTTP body.
                await page.route('**/syntra_frontend.js',route=>route.fulfill({
                    contentType:'application/javascript',
                    body:'export default function init({module_or_path}) { void module_or_path.arrayBuffer(); throw new WebAssembly.LinkError("missing import"); }',
                }));
            }
            await page.exposeFunction('finishTestStream', () => {
                if (interrupt) stream?.destroy();
                else stream?.end(Buffer.from([0,1,0]));
            });
            await page.addInitScript(abort => {
                const marks = new PerformanceObserver(list => {
                    if (list.getEntriesByName(abort ? 'syntra:WASM initialization' : 'syntra:failed').length) {
                        marks.disconnect();
                        const finish = () => void (window as Window & {finishTestStream?:()=>Promise<void>}).finishTestStream?.();
                        if (abort) finish();
                        else setTimeout(finish, 450);
                    }
                });
                marks.observe({type:'mark'});
            },interrupt);
            await expect(gotoCalc(page,id,token,user)).rejects.toThrow('Calc startup failed during WASM initialization');
            const record = JSON.parse(info.attachments.find(a=>a.name==='calc-startup')!.body!.toString());
            const resource = record.requests[wasm];
            expect(resource).toMatchObject({status:200, expectedBytes:11});
            expect(record.stages.map((m:{name:string})=>m.name))
                .toEqual(['module import','WASM request','WASM initialization','failed']);
            const failure = record.stages.at(-1);
            expect(failure.error).toBeTruthy();
            const timing = record.transfers.find((t:{path:string})=>t.path===wasm);
            if (interrupt) {
                expect(resource.failure).toBeTruthy();
                expect(record.failure).toMatchObject({status:200, finished:false, networkError:resource.failure, exception:failure.error});
                expect(resource.finished).toBeUndefined();
                if (timing) expect(timing.encodedBodySize).toBeLessThan(11);
            } else {
                expect(failure.error).toBe('LinkError');
                expect(resource.finished).toBe(true);
                expect(resource.failure).toBeUndefined();
                expect(timing.encodedBodySize).toBe(11);
                expect(timing.responseEnd).toBeGreaterThan(failure.ms);
                expect(record.failure).toMatchObject({exception:'LinkError', status:200, finished:true,
                    pendingOnExit:record.pendingOnExit.includes(wasm), networkError:null});
                expect(record.failure.afterHeadersMs).toBeGreaterThanOrEqual(0);
                expect(record.failure.afterEndMs).toBeLessThan(0);
            }
        } finally {
            server.close();
            server.closeAllConnections();
        }
    });
}

for (const [mode, title] of [
    ['stream', 'when the compiler is unavailable'],
    ['transient', 'with a transient compiler refusal'],
    ['delayed', 'with recovery after two page refusals'],
    ['page', 'with a page-only compiler refusal'],
] as const) {
    test('Calc identifies WASM startup failure ' + title + ' @ui', async ({request,page}, info) => {
        const {id, token, user} = await createCalcDoc(request);
        await page.addInitScript(mode => {
            if (mode !== 'stream') {
                const NativeModule = WebAssembly.Module;
                let remaining = mode === 'transient' ? 1 : mode === 'delayed' ? 2 : Infinity;
                WebAssembly.Module = new Proxy(NativeModule, {
                    construct() {
                        if (--remaining === 0) WebAssembly.Module = NativeModule;
                        throw new Error('no WebAssembly compiler available');
                    },
                });
            }
            WebAssembly.instantiateStreaming = async () => {
                performance.mark('test:stream');
                throw new Error('no WebAssembly compiler available');
            };
        }, mode);
        await expect(gotoCalc(page, id, token, user)).rejects.toThrow('Calc startup failed during WASM initialization');
        const alert = page.getByRole('alert');
        await expect(alert).toHaveAttribute('data-startup-reason', 'compiler-unavailable');
        await expect(alert).toContainText(mode !== 'stream' ? 'compiler is unavailable' : 'could not compile Syntra Office');
        const record = JSON.parse(info.attachments.find(a => a.name === 'calc-startup')!.body!.toString());
        expect(record.failure).toMatchObject({exception:'Error', reason:'compiler-unavailable', status:200,
            finished:true, networkError:null});
        expect(record.stages.at(-1)).toMatchObject({name:'compiler probe', result:mode !== 'stream' ? 'Error: no WebAssembly compiler available' : 'compiled'});
        const refusal = 'Error: no WebAssembly compiler available';
        const twice = mode === 'page' || mode === 'delayed';
        expect(record.compilerProbe).toBe(twice ? refusal : 'compiled');
        if (twice) {
            expect(record.workerProbe.pageAfter.result).toBe(mode === 'page' ? refusal : 'compiled');
            expect(record.workerProbe.pageAfter.ms).toBeGreaterThanOrEqual(record.workerProbe.ms);
        } else {
            expect(record.workerProbe.pageAfter).toBeUndefined();
        }
        expect(record.workerProbe.result).toBe('compiled');
        expect(record.workerProbe.ms).toBeGreaterThanOrEqual(record.compilerProbeMs);
        expect(record.compilerProbeMs).toBeGreaterThanOrEqual(record.stages.at(-1).ms);
        expect(record.errors.join(' ')).toContain('no WebAssembly compiler available');
        expect(record.transfers.filter((r:{path:string}) => r.path.endsWith('.wasm'))).toHaveLength(1);
        expect(await page.evaluate(() => performance.getEntriesByName('test:stream').length)).toBe(1);
    });
}

// Use fresh Firefox processes so neither control can affect a measured cold start.
for (const disableApi of [true,false]) {
    const scenario = disableApi ? 'Firefox WebAssembly' : 'both Firefox compilers';
    const firefoxUserPrefs: Record<string, boolean> = disableApi
        ? {...tracePrefs, 'javascript.options.wasm':false}
        : {...tracePrefs, 'javascript.options.wasm_baselinejit':false, 'javascript.options.wasm_optimizingjit':false};
    const isolated = test.extend({launchOptions:{firefoxUserPrefs}});
    isolated('Calc identifies WASM startup failure with ' + scenario + ' disabled @firefox-only @ui', async ({request,page}, info) => {
        const {id, token, user} = await createCalcDoc(request);
        const phase = disableApi ? 'WebAssembly support' : 'WASM initialization';
        await expect(gotoCalc(page, id, token, user)).rejects.toThrow('Calc startup failed during ' + phase);
        const alert = page.getByRole('alert');
        const record = JSON.parse(info.attachments.find(a => a.name === 'calc-startup')!.body!.toString());
        expect(record.firefoxProfile).toMatchObject(disableApi
            ? {wasm:false, baseline:null, optimizing:null}
            : {wasm:null, baseline:false, optimizing:false});
        if (disableApi) {
            await expect(alert).toHaveAttribute('data-startup-reason','api-unavailable');
            await expect(alert).toContainText('Enable WebAssembly');
            expect(record.failure).toMatchObject({status:null,finished:false,networkError:null});
            expect(record.stages.map((s:{name:string}) => s.name)).toEqual(['WebAssembly support','failed']);
            expect(record.transfers.map((r:{path:string}) => r.path)).toEqual(['/bootstrap.js']);
        } else {
            await expect(alert).toHaveAttribute('data-startup-reason','compiler-unavailable');
            await expect(alert).toContainText('WebAssembly compiler is unavailable');
            const refusal = 'Error: no WebAssembly compiler available';
            expect(record.errors.join(' ')).toContain(refusal);
            expect(record.stages.at(-1)).toMatchObject({name:'compiler probe', result:refusal});
            expect(record.compilerProbe).toBe(refusal);
            expect(record.workerProbe.result).toBe('refused');
            expect(record.workerProbe.pageAfter).toBeUndefined();
            expect(record.workerProbe.ms).toBeGreaterThanOrEqual(record.compilerProbeMs);
            expect(record.failure).toMatchObject({status:200,finished:true,networkError:null});
            expect(record.transfers.filter((r:{path:string}) => r.path.endsWith('.wasm'))).toHaveLength(1);
        }
    });
}

test('Calc records cold startup transfers and the first rendered sheet @ui', async ({request, page}) => {
    test.setTimeout(120_000);
    const doc = await uploadWorkbook(request, 'filtered.xlsx');
    await gotoCalc(page, doc.id, doc.token, doc.user, true);
    const diagnostic = JSON.parse(test.info().attachments.find(a => a.name === 'calc-startup')!.body!.toString());
    expect(diagnostic).toMatchObject({ready:true, phase:'ready', navigation:1, timeoutMs:120_000});
    expect(diagnostic.failure).toBeUndefined();
    expect(test.info().annotations.some(a => a.type === 'calc-startup')).toBe(false);
    const wasm = diagnostic.transfers.find((row:{path:string}) => row.path.endsWith('.wasm'));
    const [,requestStage, initialization, launch] = diagnostic.stages;
    expect(wasm.startTime).toBeGreaterThanOrEqual(requestStage.ms);
    expect(wasm.responseStart).toBeLessThanOrEqual(initialization.ms);
    expect(wasm.responseEnd).toBeLessThanOrEqual(launch.ms);
});

test('Calc plots separate scatter coordinates before and after a source edit @ui', async ({request,page,browser,browserName},info) => {
    test.setTimeout(120_000);
    const source = 'scatter-axes.xlsx';
    const doc = await uploadWorkbook(request,source);
    const proof = scatterProof(info,browserName,browser.version(),source);
    const select = (name: string) => page.locator('.sheet-tabs').getByRole('button', {name,exact:true}).click();
    const image = page.locator('img.calc-sheet-drawings');
    await gotoCalc(page,doc.id,doc.token,doc.user);
    await proof.capture(image,'source');
    await select("Q1's Data");
    await enterCell(page,'C2','4');
    await select('Report');
    await proof.capture(image,'edited',true);
    await expect(page.locator('.save-status')).toHaveText('Saved');
    await navigateCalc(page, 'reload');
    await proof.capture(image,'saved',true);
    const response = await request.post(API_BASE+'/documents/'+doc.id+'/export/pdf',
        {headers:{Authorization:'Bearer '+doc.token}, timeout:60_000});
    expect(response.status()).toBe(200);
    await proof.finish(await response.body());
});
