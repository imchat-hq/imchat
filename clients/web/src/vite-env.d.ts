/// <reference types="vite/client" />

interface ImportMetaEnv {
  /** WebSocket 基地址（默认 ws://<hostname>:8082，直连 im-service） */
  readonly VITE_WS_URL?: string;
}

interface ImportMeta {
  readonly env: ImportMetaEnv;
}