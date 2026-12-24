import { defineConfig } from '@playwright/test';
import { join } from 'node:path';

const artifacts = process.env.SYNTRA_E2E_ARTIFACTS || process.cwd();

export default defineConfig({
  testDir: './tests',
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
    {
      name: 'api-tests',
      testMatch: /.*\.api\.spec\.ts/,
    },
    {
      name: 'firefox-smoke',
      // Debug WASM redraws the entire grid on each sheet change in Firefox.
      timeout: 120_000,
      testMatch: /.*\.ui\.spec\.ts/,
      grep: /Shift-click extends a range|Calc CSV keeps the selected sheet/,
      use: { browserName: 'firefox', viewport: { width: 1280, height: 720 } },
    },
    {
      name: 'ui-tests',
      testMatch: /.*\.ui\.spec\.ts/,
      use: {
        browserName: 'chromium',
        channel: process.env.PLAYWRIGHT_CHANNEL || 'chromium',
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
