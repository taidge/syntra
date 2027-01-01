import { defineConfig } from '@playwright/test';
// A worker may launch its browser for another spec before loading Calc.
import { traceCompilers, tracePrefs } from './tests/firefox-startup';
import { basename, dirname, join } from 'node:path';
import { cpus, platform, release } from 'node:os';

// Each worker starts disposable profiles. A desktop restart request or a
// modifier held during launch must not put an automated Firefox in safe mode.
// Keep this inside the test process and out of the serialized launch options.
delete process.env.MOZ_SAFE_MODE_RESTART;
process.env.MOZ_DISABLE_SAFE_MODE_KEY = '1';

// Keep paired measurements on different engines even when a project has many repetitions.
const benchmarkWorkers = process.env.SYNTRA_CALC_BARRIER ? 1 : undefined;
const clipboard = process.env.SYNTRA_CLIPBOARD_BROWSER;
const artifacts = process.env.SYNTRA_E2E_ARTIFACTS || process.cwd();

export default defineConfig({
  testDir: './tests',
  metadata: process.env.SYNTRA_BENCHMARK ? {
    calcHost: process.env.SYNTRA_CALC_HOST ? JSON.parse(process.env.SYNTRA_CALC_HOST) : undefined,
    traceCompilers, instance: basename(dirname(artifacts)), node: process.version, arch: process.arch,
    benchmark: {...JSON.parse(process.env.SYNTRA_BENCHMARK), os:platform() + ' ' + release(), cpu:cpus()[0].model},
  } : {},
  outputDir: join(artifacts, 'test-results'),
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  retries: 0,
  workers: 2,
  reporter: [
    process.env.CI ? ['github'] : ['html', { outputFolder: join(artifacts, 'playwright-report'), open: 'never' }],
    ['json', { outputFile: join(artifacts, 'first-run.json') }],
  ],
  use: {
    baseURL: process.env.API_URL || 'http://localhost:3000',
    extraHTTPHeaders: {
      'Accept': 'application/json',
    },
    trace: 'retain-on-failure',
  },
  projects: [
    ...(['chromium','firefox'] as const).filter(name => name === clipboard).map(browserName => ({
      name: 'clipboard',
      workers: 1,
      testMatch: /calc\.ui\.spec\.ts/,
      grep: /@clipboard/,
      timeout: 120_000,
      use: {browserName,headless:false,viewport:{width:1280,height:720}},
    })),
    {
      name: 'api-tests',
      testMatch: /.*\.api\.spec\.ts/,
    },
    {
      name: 'firefox-smoke',
      workers: benchmarkWorkers,
      // Debug WASM redraws the entire grid on each sheet change in Firefox.
      timeout: 120_000,
      testMatch: /.*\.ui\.spec\.ts/,
      grep: /Shift-click extends a range|XLSX threaded replies|XLSX sparse structural edit|Calc CSV keeps the selected sheet|Calc clipboard events|PDF mixed Chinese|PDF history|Whiteboard long paths|Writer mixed script fonts|Writer tracked page breaks|Writer mixed paper sizes|Writer body page counts|Writer shared notes|Writer signed decimals|Writer page arithmetic|Writer page pictures|Writer conditional headers|Writer inline note|Writer table grid|Writer table sizing|Writer pictures|Writer columns|Writer anchors|Writer text formats|Writer preserves Strict logical indents|Writer aligns bidirectional body tabs|Writer aligns vertical tabs|Writer rotates East Asian text|Writer rotates by grapheme|Writer paginates vertical text|Writer reflows vertical paragraphs|Writer clips exact rows|Writer measures localized tabs|Writer reviews|Calc dynamic spills|Calc refreshes filtered pivots|Calc plots separate scatter|PPTX data labels|PPTX embedded formulas|PPTX plots separate scatter|Calc refreshes linked chart series|Calc prints all worksheet pages|Calc separates manual hiding|Calc ranks numeric rows|Calc identifies WASM startup|Calc records cold startup|Calc groups dates|Calc filters colors|Calc rejects duplicate coordinates|Calc recalculates the function catalog|Calc fixed arrays|PPTX transition sound|PPTX animation targets|PPTX page identity|PPTX nested geometry|PPTX fully merged row|PPTX mixed paragraph overflow|PPTX picture alpha|PPTX video poster/,
      use: { browserName: 'firefox', launchOptions:{firefoxUserPrefs:tracePrefs}, viewport: { width: 1280, height: 720 } },
    },
    {
      name: 'ui-tests',
      workers: benchmarkWorkers,
      grepInvert: /@clipboard|@firefox-only/,
      testMatch: /.*\.ui\.spec\.ts/,
      use: {
        browserName: 'chromium',
        channel: process.env.PLAYWRIGHT_CHANNEL || 'chromium',
        // The packaged application must work with only its loopback server.
        ...(process.env.SYNTRA_PACKAGE_OFFLINE === '1' && {
          proxy: { server: 'http://127.0.0.1:1', bypass: '127.0.0.1,localhost' },
          serviceWorkers: 'block' as const,
        }),
        viewport: { width: 1280, height: 720 },
      },
    },
  ],
  // Optionally start the server before tests
  webServer: process.env.CI || process.env.E2E_EXTERNAL_SERVER ? undefined : {
    command: 'cd .. && cargo run -p syntra-server',
    url: 'http://localhost:3000/api/v1/auth/me',
    reuseExistingServer: !process.env.CI,
    timeout: 180_000,
    ignoreHTTPSErrors: true,
  },
});
