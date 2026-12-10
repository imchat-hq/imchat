import { useEffect, useRef, useState, type KeyboardEvent } from 'react';
import type { MailAddr } from '../api/mail';
import { uploadAttachment as uploadMailAttachment } from '../api/mail';
import { listUsers } from '../api/users';
import Icon from '../components/Icons';
import type { UserSummary } from '../types';

export interface DraftAttachment {
  /** 已上传到文件服务的 id；没有它说明还没传成功，不能随信发出 */
  file_id?: string;
  name: string;
  size: number;
  mime?: string;
}

export interface Draft {
  id: string;
  to: MailAddr[];
  cc?: MailAddr[];
  subject: string;
  body: string;
  attachments?: DraftAttachment[];
  labels?: string[];
  updated: number;
}

interface Props {
  draft: Draft;
  domain: string;
  signature: { name: string; addr: string };
  onSave: (draft: Draft) => void;
  onDiscard: () => void;
  onSend: (draft: Draft) => Promise<void>;
}

const addressPattern = /^[^\s@]+@[^\s@]+\.[^\s@]+$/;
const LABELS = ['工作', '重要', '跟进', '个人'];
const FONT_FAMILIES = [
  ['default', '默认字体'],
  ['"PingFang SC","Microsoft YaHei",sans-serif', '无衬线'],
  ['"Songti SC","SimSun",serif', '宋体'],
  ['"Heiti SC","SimHei",sans-serif', '黑体'],
  ['Arial,Helvetica,sans-serif', 'Arial'],
] as const;
const FONT_SIZES = [
  ['2', '12px'],
  ['3', '14px'],
  ['4', '16px'],
  ['5', '18px'],
  ['6', '20px'],
] as const;
const COLORS = ['#0f172a', '#4f46e5', '#0e9f6e', '#d97706', '#e11d48'];

function formatSize(bytes: number) {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB`;
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

export default function MailComposer({ draft, domain, signature, onSave, onDiscard, onSend }: Props) {
  const dialog = useRef<HTMLDialogElement>(null);
  const editor = useRef<HTMLDivElement>(null);
  const filePicker = useRef<HTMLInputElement>(null);
  const [value, setValue] = useState<Draft>(() => ({
    ...draft,
    cc: draft.cc ?? [],
    attachments: draft.attachments ?? [],
    labels: draft.labels ?? [],
  }));
  const [address, setAddress] = useState('');
  const [ccAddress, setCcAddress] = useState('');
  const [showCc, setShowCc] = useState(!!draft.cc?.length);
  const [showLabels, setShowLabels] = useState(false);
  const [directory, setDirectory] = useState<UserSummary[]>([]);
  const [error, setError] = useState('');
  const [sending, setSending] = useState(false);
  const [uploading, setUploading] = useState(false);
  const term = address.trim().toLowerCase();
  const suggestions = term ? directory.filter(user =>
    [user.display_name, user.username].some(text => text.toLowerCase().includes(term)) &&
    !value.to.some(item => item.addr === `${user.username}@${domain}`)).slice(0, 5) : [];
  const attachments = value.attachments ?? [];
  const labels = value.labels ?? [];

  useEffect(() => {
    dialog.current?.showModal();
    let active = true;
    void listUsers().then(users => { if (active) setDirectory(users); }).catch(() => {});
    return () => { active = false; };
  }, []);

  useEffect(() => {
    const node = editor.current;
    if (node) node.innerText = draft.body;
    try { document.execCommand('styleWithCSS', false, 'true'); } catch { /* 忽略浏览器差异 */ }
  }, [draft.body]);

  function syncBody() {
    const node = editor.current;
    if (node) setValue(current => ({ ...current, body: node.innerText.replace(/\n+$/, '') }));
  }

  function format(command: string, arg?: string) {
    editor.current?.focus();
    try { document.execCommand(command, false, arg); } catch { /* 忽略浏览器差异 */ }
    syncBody();
  }

  function addRecipient(field: 'to' | 'cc', contact?: MailAddr) {
    const text = field === 'to' ? address : ccAddress;
    const entry = contact ?? { addr: text.trim(), name: '' };
    if (!entry.addr) return;
    if (!addressPattern.test(entry.addr)) {
      setError('请输入有效的邮箱地址，或选择通讯录联系人');
      return;
    }
    const list = value[field] ?? [];
    if (list.some(item => item.addr === entry.addr)) {
      if (field === 'to') setAddress(''); else setCcAddress('');
      return;
    }
    if (list.length >= 10) {
      setError(`最多可填写 10 位${field === 'to' ? '收件人' : '抄送人'}`);
      return;
    }
    setValue(current => ({ ...current, [field]: [...(current[field] ?? []), entry] }));
    if (field === 'to') setAddress(''); else setCcAddress('');
    setError('');
  }

  function removeRecipient(field: 'to' | 'cc', addr: string) {
    setValue(current => ({ ...current, [field]: (current[field] ?? []).filter(item => item.addr !== addr) }));
  }

  function withPending(): Draft | undefined {
    let next = value;
    if (address.trim()) {
      const raw = address.trim();
      if (!addressPattern.test(raw)) { setError('请输入有效的邮箱地址，或选择通讯录联系人'); return; }
      if (!next.to.some(item => item.addr === raw)) {
        if (next.to.length >= 10) { setError('最多可填写 10 位收件人'); return; }
        next = { ...next, to: [...next.to, { addr: raw, name: '' }] };
      }
    }
    if (ccAddress.trim()) {
      const raw = ccAddress.trim();
      if (!addressPattern.test(raw)) { setError('请输入有效的抄送邮箱地址'); return; }
      if (!(next.cc ?? []).some(item => item.addr === raw)) {
        if ((next.cc ?? []).length >= 10) { setError('最多可填写 10 位抄送人'); return; }
        next = { ...next, cc: [...(next.cc ?? []), { addr: raw, name: '' }] };
      }
    }
    return next;
  }

  function save() {
    const updated = withPending();
    if (updated) onSave({ ...updated, updated: Date.now() });
  }

  async function send() {
    const updated = withPending();
    if (!updated) return;
    if (!updated.to.length || !updated.subject.trim()) {
      setError('请填写收件人和邮件主题');
      return;
    }
    if (uploading) {
      setError('附件还在上传，请稍候再发送');
      return;
    }
    const missing = (updated.attachments ?? []).filter(item => !item.file_id);
    if (missing.length) {
      setError(`「${missing[0].name}」尚未上传成功，请移除后重新添加`);
      return;
    }
    setError('');
    setSending(true);
    const block = `--\n${signature.name}\n${signature.addr}`;
    const trimmed = updated.body.trimEnd();
    const body = trimmed.includes(signature.addr)
      ? trimmed
      : (trimmed ? `${trimmed}\n\n${block}` : block);
    try {
      await onSend({ ...updated, body, subject: updated.subject.trim() });
    } catch (err) {
      setError(err instanceof Error ? err.message : '发送失败');
      setSending(false);
    }
  }

  async function attach(files: FileList | null) {
    if (!files || files.length === 0) return;
    const room = 5 - (value.attachments?.length ?? 0);
    if (room <= 0) {
      setError('最多可添加 5 个附件');
      return;
    }
    setError('');
    setUploading(true);
    try {
      const uploaded: DraftAttachment[] = [];
      // 与后端一致：单文件 10MB、合计 20MB，超限直接挡在前面，避免传到一半才被拒
      let total = (value.attachments ?? []).reduce((sum, item) => sum + item.size, 0);
      for (const file of Array.from(files).slice(0, room)) {
        if (file.size > 10 * 1024 * 1024) {
          setError(`「${file.name}」超过 10MB，未添加`);
          continue;
        }
        if (total + file.size > 20 * 1024 * 1024) {
          setError(`附件合计不能超过 20MB，「${file.name}」未添加`);
          continue;
        }
        // 选完立刻传，拿到 file_id；发送时后端据此取字节，不把文件塞进邮件请求体
        const meta = await uploadMailAttachment(file);
        total += meta.size;
        uploaded.push({ name: meta.name, size: meta.size, file_id: meta.file_id, mime: meta.mime });
      }
      if (uploaded.length) {
        setValue(current => ({
          ...current,
          attachments: [...(current.attachments ?? []), ...uploaded].slice(0, 5),
        }));
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : '附件上传失败');
    } finally {
      setUploading(false);
    }
  }

  function toggleLabel(label: string) {
    setValue(current => {
      const currentLabels = current.labels ?? [];
      return {
        ...current,
        labels: currentLabels.includes(label)
          ? currentLabels.filter(item => item !== label)
          : [...currentLabels, label],
      };
    });
  }

  function recipientChips(field: 'to' | 'cc') {
    return (value[field] ?? []).map(item => (
      <span key={item.addr} title={item.addr}>
        {item.name || item.addr}
        <button className="maildesk-action" type="button" aria-label={`移除 ${item.addr}`}
          onClick={() => removeRecipient(field, item.addr)}>
          <Icon name="close" size="xs" />
        </button>
      </span>
    ));
  }

  function onEditorKeyDown(event: KeyboardEvent<HTMLDivElement>) {
    if ((event.metaKey || event.ctrlKey) && event.key === 'Enter') {
      event.preventDefault();
      void send();
    }
  }

  return <dialog ref={dialog} className="maildesk-compose" aria-labelledby="maildesk-compose-title"
    onCancel={event => { event.preventDefault(); if (!sending) save(); }}>
    <header>
      <h2 id="maildesk-compose-title">{draft.subject ? '编辑邮件' : '新邮件'}</h2>
      <button className="maildesk-action" type="button" aria-label="保存并关闭" disabled={sending} onClick={save}><Icon name="close" /></button>
    </header>
    <form onSubmit={event => { event.preventDefault(); void send(); }}>
      <fieldset disabled={sending}>
        <div className="maildesk-compose-meta">
          <div className="maildesk-compose-field">
            <label htmlFor="maildesk-recipient">收件人</label>
            <div className="maildesk-recipients">
              {recipientChips('to')}
              <input id="maildesk-recipient" autoFocus value={address} placeholder="输入姓名或邮箱，回车确认"
                onChange={event => { setAddress(event.target.value); setError(''); }}
                onKeyDown={event => {
                  if (event.nativeEvent.isComposing || !['Enter', ',', '，'].includes(event.key)) return;
                  event.preventDefault();
                  if (term) addRecipient('to');
                }} />
              <button type="button" className="maildesk-cc-toggle" onClick={() => setShowCc(current => !current)}>
                {showCc ? '收起抄送' : '抄送'}
              </button>
            </div>
          </div>
          {suggestions.length > 0 && <ul className="maildesk-suggestions" aria-label="通讯录匹配">
            {suggestions.map(user => <li key={user.id}><button type="button"
              onClick={() => addRecipient('to', { name: user.display_name || user.username, addr: `${user.username}@${domain}` })}>
              {user.display_name || user.username} <small>{user.username}@{domain}</small>
            </button></li>)}
          </ul>}
          {showCc && <div className="maildesk-compose-field">
            <label htmlFor="maildesk-cc">抄送</label>
            <div className="maildesk-recipients">
              {recipientChips('cc')}
              <input id="maildesk-cc" value={ccAddress} placeholder="输入抄送邮箱，回车确认"
                onChange={event => { setCcAddress(event.target.value); setError(''); }}
                onKeyDown={event => {
                  if (event.nativeEvent.isComposing || !['Enter', ',', '，'].includes(event.key)) return;
                  event.preventDefault();
                  if (ccAddress.trim()) addRecipient('cc');
                }} />
            </div>
          </div>}
          <div className="maildesk-compose-field">
            <label htmlFor="maildesk-subject">主题</label>
            <input id="maildesk-subject" value={value.subject} placeholder="邮件主题" maxLength={200}
              onKeyDown={event => { if (event.key === 'Enter') event.preventDefault(); }}
              onChange={event => setValue({ ...value, subject: event.target.value })} />
          </div>
        </div>

        <div className="maildesk-editor">
          <div className="maildesk-editor-toolbar" role="toolbar" aria-label="正文格式">
            <select aria-label="字体" defaultValue="default" onChange={event => {
              if (event.target.value !== 'default') format('fontName', event.target.value);
            }}>
              {FONT_FAMILIES.map(([font, label]) => <option key={font} value={font}>{label}</option>)}
            </select>
            <select aria-label="字号" defaultValue="3" onChange={event => format('fontSize', event.target.value)}>
              {FONT_SIZES.map(([size, label]) => <option key={size} value={size}>{label}</option>)}
            </select>
            <span className="maildesk-tool-divider" />
            <button type="button" className="maildesk-tool bold" title="加粗" aria-label="加粗"
              onMouseDown={event => event.preventDefault()} onClick={() => format('bold')}>B</button>
            <button type="button" className="maildesk-tool italic" title="斜体" aria-label="斜体"
              onMouseDown={event => event.preventDefault()} onClick={() => format('italic')}>I</button>
            <button type="button" className="maildesk-tool underline" title="下划线" aria-label="下划线"
              onMouseDown={event => event.preventDefault()} onClick={() => format('underline')}>U</button>
            <button type="button" className="maildesk-tool strike" title="删除线" aria-label="删除线"
              onMouseDown={event => event.preventDefault()} onClick={() => format('strikeThrough')}>S</button>
            <button type="button" className="maildesk-tool" title="无序列表" aria-label="无序列表"
              onMouseDown={event => event.preventDefault()} onClick={() => format('insertUnorderedList')}>•</button>
            <button type="button" className="maildesk-tool" title="有序列表" aria-label="有序列表"
              onMouseDown={event => event.preventDefault()} onClick={() => format('insertOrderedList')}>1.</button>
            <span className="maildesk-tool-divider" />
            <div className="maildesk-colors" aria-label="文字颜色">
              {COLORS.map(color => <button key={color} type="button" className="maildesk-color"
                style={{ background: color }} title={`文字颜色 ${color}`} aria-label={`文字颜色 ${color}`}
                onMouseDown={event => event.preventDefault()} onClick={() => format('foreColor', color)} />)}
            </div>
            <span className="maildesk-tool-divider" />
            <button type="button" className="maildesk-tool maildesk-tool-text" title="插入附件"
              disabled={uploading}
              onMouseDown={event => event.preventDefault()} onClick={() => filePicker.current?.click()}>
              <Icon name="clip" size="sm" />{uploading ? '上传中…' : '附件'}
            </button>
            <button type="button" className={`maildesk-tool maildesk-tool-text${showLabels ? ' on' : ''}`} title="邮件标签"
              onMouseDown={event => event.preventDefault()} onClick={() => setShowLabels(current => !current)}>
              <Icon name="tag" size="sm" />标签
            </button>
            <input ref={filePicker} type="file" multiple hidden
              onChange={event => { attach(event.target.files); event.target.value = ''; }} />
          </div>
          <div ref={editor} className="maildesk-editor-body" contentEditable suppressContentEditableWarning
            role="textbox" aria-multiline="true" aria-label="正文" data-placeholder="撰写邮件…"
            onInput={syncBody} onKeyDown={onEditorKeyDown} />
          <div className="maildesk-editor-signature">
            <strong>{signature.name}</strong>
            <span>{signature.addr}</span>
            <small>此签名由发件人账号自动同步</small>
          </div>
        </div>

        {showLabels && <div className="maildesk-label-picker">
          {LABELS.map(label => <button key={label} type="button" className={labels.includes(label) ? 'on' : ''}
            onClick={() => toggleLabel(label)}>{label}</button>)}
        </div>}
        {attachments.length > 0 && <div className="maildesk-attachments">
          {attachments.map((file, index) => <span key={`${file.name}-${index}`}>
            <Icon name="file" size="sm" />{file.name}<small>{formatSize(file.size)}</small>
            <button className="maildesk-action" type="button" aria-label={`移除附件 ${file.name}`}
              onClick={() => setValue(current => ({
                ...current,
                attachments: (current.attachments ?? []).filter((_, position) => position !== index),
              }))}><Icon name="close" size="xs" /></button>
          </span>)}
        </div>}
        {labels.length > 0 && !showLabels && <div className="maildesk-compose-labels">
          {labels.map(label => <span key={label}>{label}</span>)}
        </div>}
      </fieldset>
      {error && <p role="alert" className="maildesk-error">{error}</p>}
      <footer>
        <button className="maildesk-primary" disabled={sending}><Icon name="send" size="sm" />{sending ? '发送中…' : '发送'}</button>
        <button className="maildesk-secondary" type="button" disabled={sending} onClick={save}>保存草稿</button>
        <button className="maildesk-secondary maildesk-discard" type="button" disabled={sending} onClick={() => {
          if (window.confirm('丢弃这封邮件？')) onDiscard();
        }}>丢弃</button>
      </footer>
    </form>
  </dialog>;
}
