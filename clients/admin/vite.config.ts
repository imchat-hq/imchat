import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

// 管理后台独立系统：独立部署（admin-service :8090 托管构建产物）。
// 开发模式：http://localhost:5174/ ；API 直连 admin-service（:8090）。
export default defineConfig({
  plugins: [react()],
  base: '/',
  server: {
    port: 5174,
    proxy: {
      '/api': {
        target: 'http://127.0.0.1:8090',
        changeOrigin: true,
      },
    },
  },
  build: {
    outDir: 'dist',
    sourcemap: false,
  },
});