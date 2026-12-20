import { defineConfig } from 'vitest/config'

// e2e/ はPlaywright用なのでユニットテストの対象から外す
export default defineConfig({
  test: {
    exclude: ['**/node_modules/**', 'e2e/**'],
    // polish-css.test.ts がCSS原文（?raw）を読むため
    css: true,
  },
})
