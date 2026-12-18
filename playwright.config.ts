import { defineConfig } from '@playwright/test'

// E2EはWeb版UIを対象にする。Ctrl2回押し・自動貼り付け・
// WM_CLIPBOARDUPDATE監視などWindows実機依存の部分はここでは検証できない。
// 既存のChromiumを使う場合は PITA_CHROMIUM=/path/to/chrome を指定する。
export default defineConfig({
  testDir: './e2e',
  timeout: 30_000,
  fullyParallel: false,
  workers: 1,
  reporter: [['list']],
  use: {
    baseURL: 'http://127.0.0.1:4173',
    viewport: { width: 440, height: 720 },
    permissions: ['clipboard-read', 'clipboard-write'],
    launchOptions: process.env.PITA_CHROMIUM
      ? { executablePath: process.env.PITA_CHROMIUM }
      : {},
  },
  webServer: {
    command: 'npm run build && npm run preview -- --host 127.0.0.1 --port 4173',
    url: 'http://127.0.0.1:4173',
    reuseExistingServer: !process.env.CI,
    timeout: 120_000,
  },
})
