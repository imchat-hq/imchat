/**
 * AI 助手页面（M2 W9-10）：企业知识库 RAG 问答
 *
 * - 左侧对话区：流式输出、引用溯源卡片、置信度、无依据降级提示
 * - 右侧知识库：文档列表（可见范围标识）、上传（可限定部门）、删除
 * - 权限：答案仅基于当前用户部门可见的文档（检索层过滤）
 */
import { useCallback, useEffect, useRef, useState } from 'react';
import type { ChangeEvent } from 'react';
import { askAi, deleteKbDoc, listKbDocs, uploadKbDoc } from '../api/ai';
import { fmtSize } from '../api/files';
import type { AiCitation, KbDoc } from '../types';
import Icon from '../components/Icons';
import PageHeader from '../components/PageHeader';
import { useAuth } from '../auth/AuthContext';

interface ChatTurn {
  id: number;
  role: 'user' | 'ai';
  text: string;
  /** AI 轮：完成后填充 */
  citations?: AiCitation[];
  confidence?: number;
  mode?: 'llm' | 'extractive' | 'no_basis';
  streaming?: boolean;
}

let turnSeq = 1;

export default function AiPage() {
  const { me } = useAuth();
  // 知识库仅管理员可维护；普通用户只能查询问答
  const isAdmin = (me?.roles ?? []).includes('admin');
  const [turns, setTurns] = useState<ChatTurn[]>([]);
  const [input, setInput] = useState('');
  const [busy, setBusy] = useState(false);
  const abortRef = useRef<AbortController | null>(null);
  const scrollRef = useRef<HTMLDivElement>(null);

  // 知识库
  const [docs, setDocs] = useState<KbDoc[]>([]);
  const [docsError, setDocsError] = useState('');
  const [pickFile, setPickFile] = useState<File | null>(null);
  const [depts, setDepts] = useState('');
  const [uploadPct, setUploadPct] = useState<number | null>(null);
  const [uploadError, setUploadError] = useState('');
  const fileInputRef = useRef<HTMLInputElement>(null);

  const refreshDocs = useCallback(async () => {
    setDocsError('');
    try {
      setDocs(await listKbDocs());
    } catch (e) {
      setDocsError((e as Error).message);
    }
  }, []);

  useEffect(() => {
    void refreshDocs();
  }, [refreshDocs]);

  // 新消息自动滚底
  useEffect(() => {
    const el = scrollRef.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [turns]);

  const send = useCallback(() => {
    const q = input.trim();
    if (!q || busy) return;
    setInput('');
    setBusy(true);
    const userTurn: ChatTurn = { id: turnSeq++, role: 'user', text: q };
    const aiTurnId = turnSeq++;
    setTurns((t) => [
      ...t,
      userTurn,
      { id: aiTurnId, role: 'ai', text: '', streaming: true },
    ]);

    const ctrl = askAi(q, {
      onDelta: (text) => {
        setTurns((t) =>
          t.map((x) => (x.id === aiTurnId ? { ...x, text: x.text + text } : x)),
        );
      },
      onDone: (answer) => {
        setTurns((t) =>
          t.map((x) =>
            x.id === aiTurnId
              ? {
                  ...x,
                  text: answer.text,
                  citations: answer.citations,
                  confidence: answer.confidence,
                  mode: answer.mode,
                  streaming: false,
                }
              : x,
          ),
        );
        setBusy(false);
        abortRef.current = null;
      },
      onError: (message) => {
        setTurns((t) =>
          t.map((x) =>
            x.id === aiTurnId
              ? { ...x, text: x.text || `⚠️ ${message}`, streaming: false }
              : x,
          ),
        );
        setBusy(false);
        abortRef.current = null;
      },
    });
    abortRef.current = ctrl;
  }, [input, busy]);

  const onPickFile = (e: ChangeEvent<HTMLInputElement>) => {
    const f = e.target.files?.[0];
    if (f) {
      setPickFile(f);
      setUploadError('');
    }
    e.target.value = '';
  };

  const doUpload = useCallback(() => {
    if (!pickFile || uploadPct !== null) return;
    setUploadError('');
    setUploadPct(0);
    uploadKbDoc(pickFile, depts, (pct) => setUploadPct(pct))
      .then(async () => {
        setPickFile(null);
        setDepts('');
        setUploadPct(null);
        await refreshDocs();
      })
      .catch((e: Error) => {
        setUploadPct(null);
        setUploadError(e.message);
      });
  }, [pickFile, depts, uploadPct, refreshDocs]);

  const doDelete = useCallback(
    async (doc: KbDoc) => {
      if (!window.confirm(`删除知识库文档「${doc.name}」？已摄取的内容将不可再被检索。`)) return;
      try {
        await deleteKbDoc(doc.doc_id);
        await refreshDocs();
      } catch (e) {
        setDocsError((e as Error).message);
      }
    },
    [refreshDocs],
  );

  const visLabel = (d: KbDoc): { text: string; cls: string } =>
    d.visibility.mode === 'all'
      ? { text: '全员可见', cls: 'pill g' }
      : { text: `限定：${d.visibility.dept_ids.join('、')}`, cls: 'pill y' };

  return (
    <div className="ai-panel">
      <PageHeader
        icon="ai"
        title="AI 助手"
        subtitle="基于企业知识库 · 回答均附引用来源 · 按部门权限隔离"
      />
      <div className="ai-panel-body">
      {/* ================= 对话区 ================= */}
      <div className="ai-chat">
        <div className="ai-scroll" ref={scrollRef}>
          {turns.length === 0 && (
            <div className="ai-empty">
              <Icon name="ai" size="lg" />
              <p>向 AI 助手提问企业制度、流程、规范等问题</p>
              <p className="ai-empty-sub">
                回答仅基于你有权访问的知识库文档，均附原文引用与置信度
              </p>
              <div className="ai-sugs">
                {['报销流程是什么？', '年假如何申请？', '公司的保密制度有哪些？'].map((s) => (
                  <button key={s} className="ai-sug" onClick={() => setInput(s)} disabled={busy}>
                    {s}
                  </button>
                ))}
              </div>
            </div>
          )}

          {turns.map((t) =>
            t.role === 'user' ? (
              <div className="ai-user-row" key={t.id}>
                <div className="ai-user-bub">{t.text}</div>
              </div>
            ) : (
              <div className="ai-msg" key={t.id}>
                {t.streaming && !t.text && <span className="ai-typing">思考中…</span>}
                {t.text && <div className="ai-text">{t.text}</div>}
                {t.streaming && t.text && <span className="ai-caret">▍</span>}

                {!t.streaming && t.mode === 'no_basis' && (
                  <div className="ai-nobasis">
                    <Icon name="search" size="xs" /> 知识库中未找到相关依据（可能是文档未摄取，或超出了你的部门可见范围）
                  </div>
                )}

                {!t.streaming && (t.citations?.length ?? 0) > 0 && (
                  <div className="ai-cites">
                    <div className="ai-cites-head">
                      <Icon name="clip" size="xs" /> 引用来源
                      {typeof t.confidence === 'number' && (
                        <span className={`ai-conf ${t.confidence >= 0.6 ? 'hi' : t.confidence >= 0.3 ? 'mid' : 'lo'}`}>
                          置信度 {Math.round(t.confidence * 100)}%
                        </span>
                      )}
                    </div>
                    {t.citations!.map((c) => (
                      <div className="ai-cite" key={`${c.doc_id}-${c.chunk_idx}`}>
                        <span className="ai-cite-n">[{c.n}]</span>
                        <div className="ai-cite-body">
                          <div className="ai-cite-doc">
                            <Icon name="file" size="xs" /> {c.doc_name} · 第 {c.chunk_idx + 1} 段
                            <span className="ai-cite-src">{c.source === 'hybrid' ? '向量+关键词' : c.source === 'vector' ? '向量' : '关键词'}</span>
                          </div>
                          <div className="ai-cite-snip">{c.snippet}</div>
                        </div>
                      </div>
                    ))}
                  </div>
                )}

                {!t.streaming && t.mode === 'extractive' && (t.citations?.length ?? 0) > 0 && (
                  <div className="ai-mode-hint">摘录式回答（开发模式）· 配置 LLM 后端后切换为生成式</div>
                )}
              </div>
            ),
          )}
        </div>

        <div className="ai-inputbar">
          <div className="ai-inputbox">
            <textarea
              value={input}
              onChange={(e) => setInput(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
                  e.preventDefault();
                  send();
                }
              }}
              placeholder="向 AI 助手提问…（Enter 发送，Shift+Enter 换行）"
              rows={2}
              disabled={busy}
            />
            <div className="ai-input-actions">
              {busy ? (
                <button
                  className="ai-send stop"
                  onClick={() => {
                    abortRef.current?.abort();
                    setBusy(false);
                  }}
                >
                  <Icon name="close" size="xs" /> 停止
                </button>
              ) : (
                <button className="ai-send" onClick={send} disabled={!input.trim()}>
                  <Icon name="send" size="xs" /> 发送
                </button>
              )}
            </div>
          </div>
        </div>
      </div>

      {/* ================= 知识库侧栏 ================= */}
      <div className="ai-side">
        <div className="ai-side-title">
          <Icon name="book" size="sm" /> 知识库
          <span className="ai-side-count">{docs.length} 篇</span>
        </div>

        <div className="ai-side-list">
          {docsError && <div className="ai-side-err">{docsError}</div>}
          {!docsError && docs.length === 0 && (
            <div className="ai-side-empty">暂无文档，上传后即可问答</div>
          )}
          {docs.map((d) => {
            const v = visLabel(d);
            return (
              <div className="kbd-doc" key={d.doc_id}>
                <Icon name={d.visibility.mode === 'all' ? 'file' : 'lock'} size="xs" />
                <div className="kbd-doc-main">
                  <div className="kbd-doc-name" title={d.name}>{d.name}</div>
                  <div className="kbd-doc-meta">
                    {d.chunk_count} 块 · {fmtSize(d.size)} · <span className={v.cls}>{v.text}</span>
                  </div>
                </div>
                {isAdmin && (
                  <button
                    className="kbd-doc-del"
                    title="删除文档"
                    onClick={() => void doDelete(d)}
                  >
                    <Icon name="close" size="xs" />
                  </button>
                )}
              </div>
            );
          })}
        </div>

        <div className="ai-upload">
          {isAdmin ? (
            <>
              <input
                ref={fileInputRef}
                type="file"
                accept=".md,.markdown,.txt,.log,.csv,.tsv,.json,.yaml,.yml,.ini,.conf,.pdf,.docx,.xlsx,.pptx"
                hidden
                onChange={onPickFile}
              />
              <button
                className="btn ghost ai-upload-btn"
                onClick={() => fileInputRef.current?.click()}
                disabled={uploadPct !== null}
              >
                <Icon name="plus" size="xs" /> 上传文档
              </button>
              {pickFile && (
                <div className="ai-upload-pick">
                  <div className="ai-upload-name">
                    <Icon name="file" size="xs" /> {pickFile.name}（{fmtSize(pickFile.size)}）
                  </div>
                  <input
                    className="ai-upload-depts"
                    placeholder="可见部门，逗号分隔（空 = 全员）"
                    value={depts}
                    onChange={(e) => setDepts(e.target.value)}
                  />
                  <div className="ai-upload-actions">
                    <button className="btn sm" onClick={doUpload} disabled={uploadPct !== null}>
                      {uploadPct === null ? '开始摄取' : `摄取中 ${uploadPct}%`}
                    </button>
                    <button
                      className="btn ghost sm"
                      onClick={() => {
                        setPickFile(null);
                        setUploadError('');
                      }}
                      disabled={uploadPct !== null}
                    >
                      取消
                    </button>
                  </div>
                </div>
              )}
              {uploadError && <div className="ai-side-err">{uploadError}</div>}
              <div className="ai-side-note">
                支持 Markdown / 文本 / PDF / Word / Excel / PPT（docx/xlsx/pptx）；仅管理员可上传维护
              </div>
            </>
          ) : (
            <div className="ai-side-note">
              知识库由管理员维护；你可以直接提问，答案仅基于你有权访问的文档
            </div>
          )}
        </div>
      </div>
      </div>
    </div>
  );
}