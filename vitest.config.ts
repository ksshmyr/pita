import { defineConfig } from 'vitest/config'

// e2e/ はPlaywright用なのでユニットテストの対象から外す
export default defineConfig({
  test: {
    exclude: ['**/node_modules/**', 'e2e/**'],
  },
})
