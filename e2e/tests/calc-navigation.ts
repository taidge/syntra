import { expect, test, type ConsoleMessage, type Page, type Request, type Response, type TestInfo } from '@playwright/test';
import { compilerEvent, firefoxProfile, traceCompilers, workerProbePath } from './firefox-startup';

// Test fixtures can consume part of the timeout before beforeEach. This
// clock therefore gives an upper bound, not a new deadline for each page.
const startupClocks = new WeakMap<TestInfo, {start:number, count:number}>();
export function startCalcClock({}, info: TestInfo) {
    startupClocks.set(info, {start:performance.now(), count:0});
}

// A dedicated worker has its own global. Serve the probe from memory at a
// same-origin URL allowed by the shell policy. Only run after both page samples.
async function probeWorker(page: Page, budget: number, recheckPage: boolean) {
    if (budget < 1) return {result:'no-budget'};
    const url = new URL(workerProbePath, page.url()).href;
    const body = `
        try {
            new WebAssembly.Module(Uint8Array.of(0,97,115,109,1,0,0,0));
            postMessage('compiled');
        } catch (error) {
            postMessage(String(error) === 'Error: no WebAssembly compiler available' ? 'refused' : 'other-error');
        }`;
    try {
        await page.route(url, route => route.fulfill({contentType:'text/javascript', body}), {times:1});
        return await page.evaluate(async ({url, timeout, recheckPage}) => {
            const worker = new Worker(url);
            let timer: number | undefined;
            try {
                const result = await new Promise<string>(resolve => {
                    worker.onmessage = event => resolve(event.data);
                    worker.onerror = event => {
                        event.preventDefault();
                        resolve('worker-error');
                    };
                    timer = window.setTimeout(() => resolve('timeout'), timeout);
                });
                const ms = performance.now();
                if (!recheckPage || result !== 'compiled') return {result, ms};
                // The worker started after two page refusals. Try the page again
                // on receipt, before any other task can run in this global.
                let outcome;
                try {
                    new WebAssembly.Module(Uint8Array.of(0,97,115,109,1,0,0,0));
                    outcome = 'compiled';
                } catch (error) {
                    outcome = String(error);
                }
                return {result, ms, pageAfter: {result:outcome, ms:performance.now()}};
            } finally {
                clearTimeout(timer);
                worker.terminate();
            }
        }, {url, recheckPage, timeout:Math.min(2000, budget)});
    } catch {
        return {result:'unavailable'};
    }
}

// Collect evidence on the actual failing navigation, including benchmark runs.
export async function navigateCalc(page: Page, target: 'reload' | { id: string, verifyColdStart?: boolean }) {
    const verifyColdStart = target !== 'reload' && target.verifyColdStart;
    const info = test.info();
    const clock = startupClocks.get(info)!;
    const navigation = ++clock.count;
    let phase = 'navigation';
    const errors: string[] = [];
    const resources = new Map<string, {status?:number, expectedBytes?:number, finished?:boolean, failure?:string}>();
    for (const path of ['/bootstrap.js', '/assets/syntra_frontend.js', '/assets/syntra_frontend_bg.wasm']) {
        resources.set(path, {});
    }
    const pending = new Map<string, Response>();
    const responseReceived = (response: Response) => {
        const entry = resources.get(new URL(response.url()).pathname);
        if (!entry) return;
        pending.set(new URL(response.url()).pathname,response);
        entry.status = response.status();
        const length = response.headers()['content-length'];
        if (length) entry.expectedBytes = Number(length);
    };
    const finished = (req: Request) => {
        const path = new URL(req.url()).pathname;
        pending.delete(path);
        const entry = resources.get(path);
        if (entry) entry.finished = true;
    };
    const failed = (req: Request) => {
        const path = new URL(req.url()).pathname;
        pending.delete(path);
        const entry = resources.get(path);
        if (entry) entry.failure = req.failure()?.errorText ?? 'Request failed';
    };
    const compilerEvents: string[] = [];
    let probe: 'later' | 'recheck' = 'later';
    const observe = (event: ConsoleMessage) => {
        const value = compilerEvent(page, event, probe);
        if (value) compilerEvents.push(value);
    };
    if (traceCompilers) page.on('console', observe);
    const message = (event: ConsoleMessage) => {
        if (event.type() === 'error' && event.text().includes('Syntra Office failed')) errors.push(event.text());
    };
    const pageError = (error: Error) => errors.push(error.message);
    page.on('response', responseReceived).on('requestfinished', finished).on('requestfailed', failed)
        .on('console', message).on('pageerror', pageError);
    const start = performance.now();
    const elapsedBeforeMs = start - clock.start;
    const remainingAtStartMs = info.timeout ? Math.max(0, info.timeout - elapsedBeforeMs) : null;
    let ready = false;
    try {
        if (target === 'reload') {
            // The driver can issue a fresh navigation on older Firefox builds.
            await Promise.all([
                page.waitForEvent('framenavigated', frame => frame === page.mainFrame()),
                page.evaluate(() => location.reload()),
            ]);
            await page.waitForLoadState();
        } else await page.goto(`/calc/${target.id}`);
        phase = 'wait for sheet or alert';
        await page.locator('.sheet-grid, #main[data-startup-failure]').first().waitFor({state:'visible'});
        phase = 'read startup status';
        const failed = await page.locator('#main').getAttribute('data-startup-failure');
        if (failed) {
            phase = failed;
            throw new Error('Calc startup failed during ' + failed);
        }
        if (verifyColdStart) {
            phase = 'verify first total';
            await expect(page.locator('.sheet-grid button[aria-label="C10"]')).toHaveText('133');
        }
        phase = 'ready';
        ready = true;
    } finally {
        const elapsedMs = performance.now() - start;
        const pendingOnExit = [...pending.keys()];
        const tailStart = performance.now();
        // A streaming decoder can fail before the resource timing entry
        // exists. Keep listening briefly without changing the measured
        // navigation time, delaying successful loads or retrying the app.
        const budget = Math.min(2000, (remainingAtStartMs ?? Infinity) - elapsedMs - 500);
        if (!ready && pending.size && budget > 0) {
            let timer: ReturnType<typeof setTimeout> | undefined;
            await Promise.race([
                Promise.allSettled([...pending.values()].map(response => response.finished())),
                new Promise<void>(resolve => { timer = setTimeout(resolve, budget); }),
            ]);
            clearTimeout(timer);
        }
        page.off('response', responseReceived).off('requestfinished', finished).off('requestfailed', failed)
            .off('console', message).off('pageerror', pageError);
        try {
            if (!ready || verifyColdStart) await record(elapsedMs, pendingOnExit, performance.now() - tailStart);
        } finally {
            page.off('console', observe);
        }
    }

    async function record(elapsedMs:number, pendingOnExit:string[], tailMs:number) {
        const timing = await page.evaluate((paths: string[]) => {
            const stages = performance.getEntriesByType('mark')
                .filter(mark => mark.name.startsWith('syntra:'))
                .map(mark => {
                    const detail = (mark as PerformanceMark).detail;
                    return {name:mark.name.slice(7), ms:mark.startTime,
                        ...(mark.name === 'syntra:compiler probe' ? {result:detail} : {error:detail})};
                });
            const transfers = performance.getEntriesByType('resource')
                .filter(entry => paths.includes(new URL(entry.name).pathname))
                .map(entry => {
                    const {encodedBodySize, decodedBodySize, startTime, responseStart, responseEnd} = entry as PerformanceResourceTiming;
                    return {path:new URL(entry.name).pathname, encodedBodySize, decodedBodySize, startTime, responseStart, responseEnd};
                });
            const reason = document.getElementById('main')?.dataset.startupReason;
            // Only probe the failed page, after measuring it. No new fetch,
            // navigation, application launch or change to the reported result.
            let compilerProbe, compilerProbeMs;
            if (reason === 'compiler-unavailable') {
                try {
                    new WebAssembly.Module(Uint8Array.of(0,97,115,109,1,0,0,0));
                    compilerProbe = 'compiled';
                } catch (error) {
                    compilerProbe = String(error);
                }
                compilerProbeMs = performance.now();
            }
            const [entry] = performance.getEntriesByType('navigation') as PerformanceNavigationTiming[];
            return {stages, transfers, reason, compilerProbe, compilerProbeMs, navigationType:entry?.type};
        }, [...resources.keys()]).catch(() => ({stages:[],transfers:[],navigationType:undefined,reason:undefined,compilerProbe:undefined,compilerProbeMs:undefined}));
        const {stages, transfers} = timing;
        const refusal = 'Error: no WebAssembly compiler available';
        const twice = timing.compilerProbe === refusal &&
            stages.some(mark => mark.name === 'compiler probe' && 'result' in mark && mark.result === refusal);
        probe = 'recheck';
        const workerProbe = timing.reason === 'compiler-unavailable'
            ? await probeWorker(page, (remainingAtStartMs ?? Infinity) - (performance.now() - start) - 500, twice)
            : undefined;
        // Compare marks and transfer timings on the page clock only. A
        // missing or ambiguous entry is not evidence of a partial response.
        const failed = stages.find(mark => mark.name === 'failed');
        const wasm = '/assets/syntra_frontend_bg.wasm';
        const matches = transfers.filter(row => row.path === wasm);
        const transfer = matches.length === 1 ? matches[0] : undefined;
        const request = resources.get(wasm)!;
        // Firefox can synthesize both timing fields even on a pre-header abort.
        const offset = (time?:number) => failed && request.status !== undefined && time != null && time > 0
            ? failed.ms - time : null;
        const failure = failed && {
            navigation, phase, exception:failed.error, reason:timing.reason, status:request.status ?? null,
            afterHeadersMs:offset(transfer?.responseStart), afterEndMs:offset(transfer?.responseEnd),
            pendingOnExit:pendingOnExit.includes(wasm), finished:request.finished === true,
            networkError:request.failure ?? null,
        };
        if (failure) info.annotations.push({type:'calc-startup',description:JSON.stringify(failure)});
        await info.attach('calc-startup', {contentType:'application/json',body:Buffer.from(JSON.stringify({
            browser:page.context().browser()?.version(), profile:process.env.SYNTRA_E2E_PROFILE,
            compilerEvents:traceCompilers ? compilerEvents : undefined, firefoxProfile:firefoxProfile(page.context().browser()),
            navigation, navigationType:timing.navigationType, phase, timeoutMs:info.timeout, elapsedBeforeMs, remainingAtStartMs,
            ready, elapsedMs, pendingOnExit, tailMs, errors, workerProbe, compilerProbe:timing.compilerProbe, compilerProbeMs:timing.compilerProbeMs, requests:Object.fromEntries(resources), stages, transfers, failure,
        }))});
        if (ready) {
            expect(errors).toEqual([]);
            expect(stages.map(mark => mark.name)).toEqual([
                'module import','WASM request','WASM initialization','application launch','stylesheet setup','started',
            ]);
            for (const [path, entry] of resources) {
                expect(entry, path).toMatchObject({status:200, finished:true});
                const actual = transfers.find(row => row.path === path);
                expect(actual?.decodedBodySize, path).toBeGreaterThan(0);
                if (entry.expectedBytes) expect(actual?.encodedBodySize, path).toBe(entry.expectedBytes);
            }
        }
    }
}
