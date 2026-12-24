// Calc semantic-control UI tests.
// Explicit selection controls and Fill actions cover spreadsheet range editing.
// Browser gestures also support double-click, F2, and typed-character inline edits.
//
// These tests assume a syntra-server is already running at http://localhost:3000
// (it serves both the JSON API and the Glory + Sapid single-page app). Start it with
// `cargo run -p syntra-server` from the workspace root before invoking
// `npx playwright test calc.ui`. The playwright.config.ts `webServer` block
// will reuse the existing server when one is detected.

import { test, expect, Page, Locator, APIRequestContext } from '@playwright/test';
import { execFileSync } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { join } from 'node:path';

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

async function gotoCalc(page: Page, id: string, token: string, user: Record<string, unknown>) {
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
    await page.goto(`${APP_BASE}/calc/${id}`);
    // Wait for the spreadsheet to actually render before any interaction.
    await page.locator('.sheet-grid').waitFor({ state: 'visible', timeout: 30_000 });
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

function readExportedSheet(bytes: Buffer, sheetIndex = 1) {
    const python = process.platform === 'win32' ? 'python' : 'python3';
    return JSON.parse(execFileSync(python, [join(__dirname, 'read-calc-xlsx.py'), String(sheetIndex)],
        { input: bytes, encoding: 'utf8' }));
}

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
            await page.reload();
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
            expect.soft(xlsx.names.Input).toBe(qualified + (deleted ? '#REF!' : absolute(input) + ':' + absolute(input)));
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
                    await page.reload();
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
            await page.reload();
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
        await page.reload();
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

        await page.reload();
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
        await page.reload();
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
        await page.reload();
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

    test.describe('Shared system clipboard', () => {
        test.describe.configure({ mode: 'default' });
        test('system clipboard supports table paste, range copy, cut and separate undo steps', async ({ page, context }) => {
            await context.grantPermissions(['clipboard-read', 'clipboard-write'], { origin: APP_BASE });
            const previousClipboard = await page.evaluate(() => navigator.clipboard.readText());
            try {
                await page.evaluate(() => navigator.clipboard.writeText('alpha\t1\nbeta\t2'));
                await namedCell(page, 'A1').click();
                await page.keyboard.press('Control+v');
                for (const [name, value] of [['A1', 'alpha'], ['B1', '1'], ['A2', 'beta'], ['B2', '2']]) {
                    await expect(namedCell(page, name)).toHaveText(value);
                }

                await dragBetween(namedCell(page, 'A1'), namedCell(page, 'B2'));
                await page.keyboard.press('Control+c');
                await expect.poll(async () => (await page.evaluate(() => navigator.clipboard.readText())).replace(/\r\n/g, '\n'))
                    .toBe('alpha\t1\nbeta\t2');
                await page.keyboard.press('Control+x');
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
            } finally {
                await page.evaluate(value => navigator.clipboard.writeText(value), previousClipboard);
            }
        });

        test('Edit menu and overflow toolbar use the operating system clipboard', async ({ page, context }) => {
            await context.grantPermissions(['clipboard-read', 'clipboard-write'], { origin: APP_BASE });
            const previousClipboard = await page.evaluate(() => navigator.clipboard.readText());
            try {
                await enterCell(page, 'A1', 'Menu source');
                await page.getByRole('button', { name: 'Edit', exact: true }).click();
                await page.getByRole('menuitem', { name: 'Copy', exact: true }).click();
                await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe('Menu source');
                await namedCell(page, 'D4').click();
                await page.getByRole('button', { name: 'Edit', exact: true }).click();
                await page.getByRole('menuitem', { name: 'Paste', exact: true }).click();
                await expect(namedCell(page, 'D4')).toHaveText('Menu source');

                await enterCell(page, 'A2', 'Toolbar source');
                await clickToolbarAction(page, 'Copy selection');
                await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe('Toolbar source');
                await namedCell(page, 'E6').click();
                await clickToolbarAction(page, 'Paste selection');
                await expect(namedCell(page, 'E6')).toHaveText('Toolbar source');
            } finally {
                await page.evaluate(value => navigator.clipboard.writeText(value), previousClipboard);
            }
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
        await page.reload();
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

        await page.reload();
        await page.locator('.sheet-grid').waitFor({ state: 'visible' });
        await expect(cellAt(page, 0, 0)).toHaveText('42');
        await expect(page.locator('.cell.active')).toHaveClass(/cell-bold/);
        await expect(page.locator('.cell.active')).toHaveAttribute('colspan', '2');
    });
});
