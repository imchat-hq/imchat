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
        // 本机 8080 可能被其他项目占用，开发网关默认使用 8180（scripts/open-multi.sh 同）
        target: 'http://127.0.0.1:8180',
        changeOrigin: true,
      },
    },
  },
  build: {
    outDir: 'dist',
    sourcemap: false,
  },
});