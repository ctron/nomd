import { defineConfig } from '@playwright/test';

const baseURL = 'http://127.0.0.1:6062';

export default defineConfig({
  testDir: './tests',
  use: { baseURL },
  webServer: {
    cwd: '../crates/frontend',
    command: 'trunk serve --release --locked --no-autoreload --address 127.0.0.1 --port 6062',
    url: baseURL,
    timeout: 180_000,
  },
});
