/**
 * AI 助手 API（经网关代理到 ai-service）
 *
 * 问答为 SSE 流式：event: delta（逐 token）→ citations（引用+置信度）
 * → answer（完整回答）→ done。用 fetch + ReadableStream 手动解析。
 */
import type { AiAnswer, AiCitation, KbDoc } from '../types';
import { ApiError, getToken, UNAUTHORIZED_EVENT } from './client';
import { msg } from '../i18n/core';

// ==================== 知识库（只读） ====================

export async function listKbDocs(): Promise<KbDoc[]> {
  const resp = await fetch('/api/v1/ai/kb/documents', {
    headers: { authorization: `Bearer ${getToken() ?? ''}` },
  });
  if (!resp.ok) throw authError(resp);
  const body = (await resp.json()) as { documents: KbDoc[] };
  return body.documents;
}

// ==================== RAG 问答（SSE） ====================

export interface AskHandlers {
  /** 流式增量文本 */
  onDelta: (text: string) => void;
  /** 完成：完整回答 + 引用 + 置信度 */
  onDone: (answer: AiAnswer) => void;
  /** 流内错误事件（服务端降级信息） */
  onError?: (message: string) => void;
}

/**
 * 提问并消费 SSE 流。返回 AbortController 以便中途取消。
 */
export function askAi(question: string, h: AskHandlers): AbortController {
  const ctrl = new AbortController();
  void (async () => {
    let resp: Response;
    try {
      resp = await fetch('/api/v1/ai/chat', {
        method: 'POST',
        signal: ctrl.signal,
        headers: {
          'content-type': 'application/json',
          authorization: `Bearer ${getToken() ?? ''}`,
        },
        body: JSON.stringify({ question }),
      });
    } catch (e) {
      if ((e as Error).name === 'AbortError') return;
      h.onError?.(msg('ai.networkUnavailable'));
      return;
    }
    if (!resp.ok) {
      if (resp.status === 401) {
        window.dispatchEvent(new Event(UNAUTHORIZED_EVENT));
      }
      let message = `HTTP ${resp.status}`;
      try {
        const b = (await resp.json()) as { message?: string };
        if (b.message) message = b.message;
      } catch {
        /* ignore */
      }
      h.onError?.(message);
      return;
    }
    if (!resp.body) {
      h.onError?.(msg('ai.emptyResponse'));
      return;
    }

    // SSE 解析：按空行分事件，event: 行定类型，data: 行取 JSON
    let fullText = '';
    let citations: AiCitation[] = [];
    let confidence = 0;
    let mode: AiAnswer['mode'] = 'extractive';
    let finished = false;

    const reader = resp.body.getReader();
    const decoder = new TextDecoder();
    let buf = '';
    try {
      while (true) {
        const { done, value } = await reader.read();
        if (done) break;
        buf += decoder.decode(value, { stream: true });
        let sep: number;
        while ((sep = buf.indexOf('\n\n')) >= 0) {
          const raw = buf.slice(0, sep);
          buf = buf.slice(sep + 2);
          let event = 'message';
          const dataLines: string[] = [];
          for (const line of raw.split('\n')) {
            if (line.startsWith('event:')) event = line.slice(6).trim();
            else if (line.startsWith('data:')) dataLines.push(line.slice(5).trim());
          }
          if (dataLines.length === 0) continue;
          const dataStr = dataLines.join('\n');
          let data: Record<string, unknown>;
          try {
            data = JSON.parse(dataStr) as Record<string, unknown>;
          } catch {
            continue;
          }
          switch (event) {
            case 'delta': {
              const t = (data.text as string) ?? '';
              fullText += t;
              h.onDelta(t);
              break;
            }
            case 'citations': {
              citations = (data.items as AiCitation[]) ?? [];
              confidence = (data.confidence as number) ?? 0;
              break;
            }
            case 'answer': {
              const t = (data.text as string) ?? '';
              if (t) fullText = t; // 服务端后处理后的完整回答（可能降级改写）
              mode = (data.mode as AiAnswer['mode']) ?? 'extractive';
              break;
            }
            case 'error': {
              h.onError?.((data.message as string) ?? msg('ai.serviceError'));
              break;
            }
            case 'done': {
              finished = true;
              break;
            }
            default:
              break;
          }
        }
      }
    } catch (e) {
      if ((e as Error).name === 'AbortError') return;
      // 流中断：按已收到内容收尾
    }
    h.onDone({ text: fullText, mode, citations, confidence });
    void finished;
  })();
  return ctrl;
}

function authError(resp: Response): ApiError {
  if (resp.status === 401) {
    window.dispatchEvent(new Event(UNAUTHORIZED_EVENT));
  }
  return new ApiError(
    msg('ai.requestHttpFailed', { status: resp.status }),
    resp.status,
    resp.status,
  );
}