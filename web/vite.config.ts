import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'

// Override with BELEGBAR_BACKEND=http://host:port for testing against another server.
const backend = process.env.BELEGBAR_BACKEND ?? 'http://127.0.0.1:7337'

export default defineConfig({
  plugins: [vue()],
  server: {
    proxy: {
      '/api': backend,
      '/belege': backend,
    },
  },
  preview: {
    proxy: {
      '/api': backend,
      '/belege': backend,
    },
  },
  build: {
    outDir: 'dist',
    emptyOutDir: true,
    chunkSizeWarningLimit: 1500,
  },
})
