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
import { useI18n } from '../i18n';

const SUGGESTION_KEYS = [
  'ai.suggestionReimburse',
  'ai.suggestionLeave',
  'ai.suggestionConfidential',
] as const;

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
  const { t, formatNumber } = useI18n();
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
      if (!window.confirm(t('ai.deleteConfirm', { name: doc.name }))) return;
      try {
        await deleteKbDoc(doc.doc_id);
        await refreshDocs();
      } catch (e) {
        setDocsError((e as Error).message);
      }
    },
    [refreshDocs, t],
  );

  const visLabel = (d: KbDoc): { text: string; cls: string } =>
    d.visibility.mode === 'all'
      ? { text: t('ai.visibleAll'), cls: 'pill g' }
      : {
          text: t('ai.visibleLimited', {
            depts: d.visibility.dept_ids.join(t('ai.deptListSeparator')),
          }),
          cls: 'pill y',
        };

  return (
    <div className="ai-panel">
      <PageHeader
        icon="ai"
        title={t('nav.ai')}
        subtitle={t('ai.subtitle')}
      />
      <div className="ai-panel-body">
      {/* ================= 对话区 ================= */}
      <div className="ai-chat">
        <div className="ai-scroll" ref={scrollRef}>
          {turns.length === 0 && (
            <div className="ai-empty">
              <Icon name="ai" size="lg" />
              <p>{t('ai.emptyTitle')}</p>
              <p className="ai-empty-sub">
                {t('ai.emptySub')}
              </p>
              <div className="ai-sugs">
                {SUGGESTION_KEYS.map((key) => {
                  const s = t(key);
                  return (
                    <button key={key} className="ai-sug" onClick={() => setInput(s)} disabled={busy}>
                      {s}
                    </button>
                  );
                })}
              </div>
            </div>
          )}

          {turns.map((turn) =>
            turn.role === 'user' ? (
              <div className="ai-user-row" key={turn.id}>
                <div className="ai-user-bub">{turn.text}</div>
              </div>
            ) : (
              <div className="ai-msg" key={turn.id}>
                {turn.streaming && !turn.text && <span className="ai-typing">{t('ai.thinking')}</span>}
                {turn.text && <div className="ai-text">{turn.text}</div>}
                {turn.streaming && turn.text && <span className="ai-caret">▍</span>}

                {!turn.streaming && turn.mode === 'no_basis' && (
                  <div className="ai-nobasis">
                    <Icon name="search" size="xs" /> {t('ai.noBasis')}
                  </div>
                )}

                {!turn.streaming && (turn.citations?.length ?? 0) > 0 && (
                  <div className="ai-cites">
                    <div className="ai-cites-head">
                      <Icon name="clip" size="xs" /> {t('ai.citations')}
                      {typeof turn.confidence === 'number' && (
                        <span className={`ai-conf ${turn.confidence >= 0.6 ? 'hi' : turn.confidence >= 0.3 ? 'mid' : 'lo'}`}>
                          {t('ai.confidence', { confidence: Math.round(turn.confidence * 100) })}
                        </span>
                      )}
                    </div>
                    {turn.citations!.map((c) => (
                      <div className="ai-cite" key={`${c.doc_id}-${c.chunk_idx}`}>
                        <span className="ai-cite-n">[{c.n}]</span>
                        <div className="ai-cite-body">
                          <div className="ai-cite-doc">
                            <Icon name="file" size="xs" /> {c.doc_name} · {t('ai.citationSegment', { index: c.chunk_idx + 1 })}
                            <span className="ai-cite-src">{c.source === 'hybrid' ? t('ai.sourceHybrid') : c.source === 'vector' ? t('ai.sourceVector') : t('ai.sourceKeyword')}</span>
                          </div>
                          <div className="ai-cite-snip">{c.snippet}</div>
                        </div>
                      </div>
                    ))}
                  </div>
                )}

                {!turn.streaming && turn.mode === 'extractive' && (turn.citations?.length ?? 0) > 0 && (
                  <div className="ai-mode-hint">{t('ai.extractiveHint')}</div>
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
              placeholder={t('ai.inputPlaceholder')}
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
                  <Icon name="close" size="xs" /> {t('ai.stop')}
                </button>
              ) : (
                <button className="ai-send" onClick={send} disabled={!input.trim()}>
                  <Icon name="send" size="xs" /> {t('ai.send')}
                </button>
              )}
            </div>
          </div>
        </div>
      </div>

      {/* ================= 知识库侧栏 ================= */}
      <div className="ai-side">
        <div className="ai-side-title">
          <Icon name="book" size="sm" /> {t('ai.kbTitle')}
          <span className="ai-side-count">{t('ai.docCount', { count: formatNumber(docs.length) })}</span>
        </div>

        <div className="ai-side-list">
          {docsError && <div className="ai-side-err">{docsError}</div>}
          {!docsError && docs.length === 0 && (
            <div className="ai-side-empty">{t('ai.noDocs')}</div>
          )}
          {docs.map((d) => {
            const v = visLabel(d);
            return (
              <div className="kbd-doc" key={d.doc_id}>
                <Icon name={d.visibility.mode === 'all' ? 'file' : 'lock'} size="xs" />
                <div className="kbd-doc-main">
                  <div className="kbd-doc-name" title={d.name}>{d.name}</div>
                  <div className="kbd-doc-meta">
                    {t('ai.chunkCount', { count: formatNumber(d.chunk_count) })} · {fmtSize(d.size)} · <span className={v.cls}>{v.text}</span>
                  </div>
                </div>
                {isAdmin && (
                  <button
                    className="kbd-doc-del"
                    title={t('ai.deleteDoc')}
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
                <Icon name="plus" size="xs" /> {t('ai.uploadDoc')}
              </button>
              {pickFile && (
                <div className="ai-upload-pick">
                  <div className="ai-upload-name">
                    <Icon name="file" size="xs" /> {pickFile.name}
                    {t('ai.fileSizeSuffix', { size: fmtSize(pickFile.size) })}
                  </div>
                  <input
                    className="ai-upload-depts"
                    placeholder={t('ai.deptsPlaceholder')}
                    value={depts}
                    onChange={(e) => setDepts(e.target.value)}
                  />
                  <div className="ai-upload-actions">
                    <button className="btn sm" onClick={doUpload} disabled={uploadPct !== null}>
                      {uploadPct === null
                        ? t('ai.startIngest')
                        : t('ai.ingesting', { pct: uploadPct })}
                    </button>
                    <button
                      className="btn ghost sm"
                      onClick={() => {
                        setPickFile(null);
                        setUploadError('');
                      }}
                      disabled={uploadPct !== null}
                    >
                      {t('ai.cancel')}
                    </button>
                  </div>
                </div>
              )}
              {uploadError && <div className="ai-side-err">{uploadError}</div>}
              <div className="ai-side-note">
                {t('ai.uploadNote')}
              </div>
            </>
          ) : (
            <div className="ai-side-note">
              {t('ai.kbAdminNote')}
            </div>
          )}
        </div>
      </div>
      </div>
    </div>
  );
}