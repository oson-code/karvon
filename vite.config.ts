import { fileURLToPath } from 'node:url'
import tailwindcss from '@tailwindcss/vite'
import react from '@vitejs/plugin-react'
import { defineConfig } from 'vite'

const src = (path: string) => fileURLToPath(new URL(`./src/${path}`, import.meta.url))
const folders = ['components', 'hooks', 'layouts', 'modules', 'providers', 'router', 'services', 'store', 'utils']

export default defineConfig({
  plugins: [react(), tailwindcss()],
  resolve: {
    alias: [
      { find: /^@\//, replacement: src('') },
      ...folders.map((folder) => ({ find: `~${folder}`, replacement: src(folder) })),
    ],
  },
  server: { host: '127.0.0.1', port: 3000, strictPort: true },
  // Older webviews still in use: Safari 16 on macOS 13, WebView2 and WebKitGTK are newer.
  build: { target: 'safari16', chunkSizeWarningLimit: 1500 },
})
