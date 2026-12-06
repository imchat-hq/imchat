import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

// 开发模式：HTTP API 全部走网关（单源），由网关反向代理到 auth/im 服务。
// WebSocket 直连 im-service（见 src/api/client.ts 的 wsUrl），
// 也可用 VITE_WS_URL 环境变量覆盖。
export default defineConfig({
  plugins: [react()],
  server: {
    port: 5173,
    proxy: {
      '/api': {
        target: 'http://127.0.0.1:8080',
        changeOrigin: true,
      },
    },
  },
  build: {
    outDir: 'dist',
    sourcemap: false,
  },
});