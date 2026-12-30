import { defineConfig } from 'vitest/config'
import { svelte } from '@sveltejs/vite-plugin-svelte'
import { readFileSync } from 'node:fs'
import { fileURLToPath, URL } from 'node:url'

function readAppVersion(): string {
  try {
    const path = fileURLToPath(new URL('../Cargo.toml', import.meta.url))
    const toml = readFileSync(path, 'utf8')
    const section = toml.split('[workspace.package]')[1] ?? ''
    return section.match(/version\s*=\s*"([^"]+)"/)?.[1] ?? '0.2.0'
  } catch {
    return '0.2.0'
  }
}

const apiTarget = process.env.WEBMAIL_VITE_API_TARGET?.trim() || 'http://127.0.0.1:8080'
const devPort = Number(process.env.WEBMAIL_VITE_PORT || 1420)

export default defineConfig({
  plugins: [svelte()],
  define: {
    __APP_VERSION__: JSON.stringify(readAppVersion()),
    __BUILD_TIME__: JSON.stringify(new Date().toISOString())
  },
  resolve: {
    alias: {
      '@': fileURLToPath(new URL('./src', import.meta.url))
    }
  },
  server: {
    host: '127.0.0.1',
    port: devPort,
    strictPort: true,
    watch: {
      awaitWriteFinish: { stabilityThreshold: 120, pollInterval: 40 }
    },
    proxy: {
      '/api': {
        target: apiTarget,
        changeOrigin: true
      }
    }
  },
  preview: {
    host: '127.0.0.1',
    port: 4173,
    proxy: {
      '/api': {
        target: apiTarget,
        changeOrigin: true
      }
    }
  },
  build: {
    outDir: 'dist',
    emptyOutDir: true,
    chunkSizeWarningLimit: 1200
  },
  test: {
    environment: 'node',
    include: ['src/**/*.test.ts']
  }
})
