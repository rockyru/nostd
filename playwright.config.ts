import { defineConfig } from '@playwright/test';

// E2E_PORT lets the suite run beside a `pnpm tauri dev` already serving 1420
// (otherwise the existing server, possibly from another checkout, is reused).
const port = Number(process.env.E2E_PORT ?? 1420);

export default defineConfig({
  testDir: './tests/e2e',
  timeout: 30_000,
  use: {
    baseURL: `http://localhost:${port}`,
    headless: true,
  },
  webServer: {
    command: `pnpm dev --port ${port} --strictPort`,
    url: `http://localhost:${port}`,
    reuseExistingServer: !process.env.CI,
    timeout: 30_000,
  },
});
