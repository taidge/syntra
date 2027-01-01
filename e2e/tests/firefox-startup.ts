import { firefox, type Browser, type ConsoleMessage, type Page } from '@playwright/test';
import type { ChildProcess } from 'node:child_process';
import { subscribe } from 'node:diagnostics_channel';
import { lstatSync, readFileSync, realpathSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, dirname, join } from 'node:path';

export const workerProbePath = '/test-calc-compiler-worker.js';
export const traceCompilers = process.env.SYNTRA_FIREFOX_COMPILER_TRACE === '1';
export const tracePrefs: Record<string, boolean> = traceCompilers ? {'javascript.options.wasm_trace_api':true} : {};

// Keep the native API call and the available tiers separate. Firefox emits
// the former even on refusal. Absence of the latter cannot identify a cause.
export function compilerEvent(page: Page, event: ConsoleMessage, probe: 'later' | 'recheck') {
    if (event.type() !== 'warning') return;
    const warning = /^\[JavaScript Warning: "WebAssembly verbose: ([^"]+)"/.exec(event.text())?.[1];
    if (!warning) return;
    const url = event.location().url;
    const origin = new URL(page.url()).origin;
    const source = url === origin + '/assets/syntra_frontend.js' ? 'loader'
        : url === origin + '/bootstrap.js' ? 'immediate'
        : url === origin + workerProbePath ? 'worker'
        : /^debugger eval code line \d+ > eval$/.test(url) ? probe : undefined;
    if (!source) return;
    if (warning === 'async instantiateStreaming() started' || warning === 'sync new Module() started')
        return source + ':start';
    const tiers = /^available wasm compilers: tier1=(baseline|none) tier2=(ion|none)$/.exec(warning);
    if (tiers) return source + ':' + tiers.slice(1).filter(t => t !== 'none').join('+');
}

// Observe only the test worker's own Playwright launches. Never search the
// machine for Firefox profiles or publish paths, command lines or raw prefs.
const active = new Map<ChildProcess, string>();
subscribe('child_process', message => {
    const child = (message as {process:ChildProcess}).process;
    child.once('spawn', () => {
        const args = child.spawnargs;
        if (!args.includes('-juggler-pipe') || child.spawnfile !== firefox.executablePath()) return;
        const index = args.indexOf('-profile');
        const profile = index >= 0 && args[index + 1];
        if (!profile || !/^playwright_firefoxdev_profile-[A-Za-z0-9]+$/.test(basename(profile))) return;
        active.set(child, profile);
        child.once('exit', () => active.delete(child));
    });
});

export function firefoxProfile(browser: Browser | null) {
    if (browser?.browserType().name() !== 'firefox') return;
    if (active.size !== 1) return {unavailable: active.size ? 'ambiguous' : 'unobserved'};
    const [[child, profile]] = active;
    try {
        if (!lstatSync(profile).isDirectory() || realpathSync(dirname(profile)) !== realpathSync(tmpdir()))
            return {unavailable:'unexpected-directory'};
        const read = (file:string) => {
            const path = join(profile, file);
            if (!lstatSync(path).isFile()) throw new Error('Expected regular file');
            return readFileSync(path, 'utf8');
        };
        const ini = read('compatibility.ini');
        const prefs = read('prefs.js');
        const build = /^LastVersion=(\d+(?:\.\d+)+(?:[ab]\d+)?_\d+\/\d+)$/m.exec(ini)?.[1];
        if (!build) return {unavailable:'missing-build'};
        // Only explicit overrides are observable here. Neither a missing pref
        // nor cache invalidation determines the effective compiler state.
        const overrides = new Map<string,boolean>();
        const pref = /^user_pref\("javascript\.options\.wasm(_baselinejit|_optimizingjit|_trace_api)?", (true|false)\);$/gm;
        for (const match of prefs.matchAll(pref)) overrides.set(match[1] ?? '', match[2] === 'true');
        const override = (suffix:string) => overrides.get(suffix) ?? null;
        return {build, invalidateCaches:/^InvalidateCaches=1$/m.test(ini),
            safeModeArgument:child.spawnargs.some(a => /^--?safe-mode$/i.test(a)),
            trace:override('_trace_api'), wasm:override(''), baseline:override('_baselinejit'), optimizing:override('_optimizingjit')};
    } catch {
        return {unavailable:'unreadable'};
    }
}
