import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

// 开发模式：HTTP API 全部走网关（单源），由网关反向代理到各服务。
// WebSocket 也走网关同源 /ws（网关代理到 im-service 并做轮询），
// 也可用 VITE_WS_URL 环境变量覆盖为直连地址。
export default defineConfig({
  plugins: [react()],
  server: {
    port: 5173,
    proxy: {
      '/api': {
        // 本地 8080 可能被其他项目占用，开发网关默认使用 8180（scripts/open-multi.sh 同）
        target: 'http://127.0.0.1:8180',
        changeOrigin: true,
      },
      // WebSocket 经网关代理（与生产同源 /ws 一致）
      '/ws': {
        target: 'ws://127.0.0.1:8180',
        ws: true,
      },
    },
  },
  build: {
    outDir: 'dist',
    sourcemap: false,
    // 首屏体积优化（审计 P-03）：框架与会议 SDK 独立 vendor chunk；
    // livekit-client 仅由会议页懒加载 chunk 引用，不会进入首屏。
    rollupOptions: {
      output: {
        manualChunks(id) {
          if (!id.includes('node_modules')) return undefined;
          if (id.includes('livekit-client')) return 'vendor-livekit';
          if (
            id.includes('/react/') ||
            id.includes('/react-dom/') ||
            id.includes('/react-router') ||
            id.includes('/scheduler/')
          ) {
            return 'vendor-react';
          }
          return undefined;
        },
      },
    },
  },
});
