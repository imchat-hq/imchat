import { useEffect, useRef, useState } from 'react';
import type { MailAddr } from '../api/mail';
import { uploadAttachment as uploadMailAttachment } from '../api/mail';
import { listUsers } from '../api/users';
import Icon from '../components/Icons';
import RichTextEditor from '../components/RichTextEditor';
import { useI18n, type MessageKey } from '../i18n';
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
  /** 带格式的 HTML 正文；发送时随 body 一起走 multipart/alternative */
  bodyHtml?: string;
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
const LABELS: MessageKey[] = [
  'mail.composeLabel.work',
  'mail.composeLabel.important',
  'mail.composeLabel.followup',
  'mail.composeLabel.personal',
];

function formatSize(bytes: number) {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB`;
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

export default function MailComposer({ draft, domain, signature, onSave, onDiscard, onSend }: Props) {
  const { t } = useI18n();
  const dialog = useRef<HTMLDialogElement>(null);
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

  function addRecipient(field: 'to' | 'cc', contact?: MailAddr) {
    const text = field === 'to' ? address : ccAddress;
    const entry = contact ?? { addr: text.trim(), name: '' };
    if (!entry.addr) return;
    if (!addressPattern.test(entry.addr)) {
      setError(t('mail.compose.invalidAddress'));
      return;
    }
    const list = value[field] ?? [];
    if (list.some(item => item.addr === entry.addr)) {
      if (field === 'to') setAddress(''); else setCcAddress('');
      return;
    }
    if (list.length >= 10) {
      setError(t(field === 'to' ? 'mail.compose.maxTo' : 'mail.compose.maxCc'));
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
      if (!addressPattern.test(raw)) { setError(t('mail.compose.invalidAddress')); return; }
      if (!next.to.some(item => item.addr === raw)) {
        if (next.to.length >= 10) { setError(t('mail.compose.maxTo')); return; }
        next = { ...next, to: [...next.to, { addr: raw, name: '' }] };
      }
    }
    if (ccAddress.trim()) {
      const raw = ccAddress.trim();
      if (!addressPattern.test(raw)) { setError(t('mail.compose.invalidCc')); return; }
      if (!(next.cc ?? []).some(item => item.addr === raw)) {
        if ((next.cc ?? []).length >= 10) { setError(t('mail.compose.maxCc')); return; }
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
      setError(t('mail.compose.needRecipientSubject'));
      return;
    }
    if (uploading) {
      setError(t('mail.compose.uploadingWait'));
      return;
    }
    const missing = (updated.attachments ?? []).filter(item => !item.file_id);
    if (missing.length) {
      setError(t('mail.compose.attachmentNotUploaded', { name: missing[0].name }));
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
      setError(err instanceof Error ? err.message : t('mail.compose.sendFailed'));
      setSending(false);
    }
  }

  async function attach(files: FileList | null) {
    if (!files || files.length === 0) return;
    const room = 5 - (value.attachments?.length ?? 0);
    if (room <= 0) {
      setError(t('mail.compose.maxAttachments'));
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
          setError(t('mail.compose.fileTooLarge', { name: file.name }));
          continue;
        }
        if (total + file.size > 20 * 1024 * 1024) {
          setError(t('mail.compose.totalTooLarge', { name: file.name }));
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
      setError(err instanceof Error ? err.message : t('mail.compose.uploadFailed'));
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
        <button className="maildesk-action" type="button" aria-label={t('mail.compose.removeRecipient', { addr: item.addr })}
          onClick={() => removeRecipient(field, item.addr)}>
          <Icon name="close" size="xs" />
        </button>
      </span>
    ));
  }

  return <dialog ref={dialog} className="maildesk-compose" aria-labelledby="maildesk-compose-title"
    onCancel={event => { event.preventDefault(); if (!sending) save(); }}>
    <header>
      <h2 id="maildesk-compose-title">{draft.subject ? t('mail.compose.editTitle') : t('mail.compose.newTitle')}</h2>
      <button className="maildesk-action" type="button" aria-label={t('mail.compose.saveAndClose')} disabled={sending} onClick={save}><Icon name="close" /></button>
    </header>
    <form onSubmit={event => { event.preventDefault(); void send(); }}>
      <fieldset disabled={sending}>
        <div className="maildesk-compose-meta">
          <div className="maildesk-compose-field">
            <label htmlFor="maildesk-recipient">{t('mail.compose.to')}</label>
            <div className="maildesk-recipients">
              {recipientChips('to')}
              <input id="maildesk-recipient" autoFocus value={address} placeholder={t('mail.compose.toPlaceholder')}
                onChange={event => { setAddress(event.target.value); setError(''); }}
                onKeyDown={event => {
                  if (event.nativeEvent.isComposing || !['Enter', ',', '，'].includes(event.key)) return;
                  event.preventDefault();
                  if (term) addRecipient('to');
                }} />
              <button type="button" className="maildesk-cc-toggle" onClick={() => setShowCc(current => !current)}>
                {showCc ? t('mail.compose.hideCc') : t('mail.compose.cc')}
              </button>
            </div>
          </div>
          {suggestions.length > 0 && <ul className="maildesk-suggestions" aria-label={t('mail.compose.contactsMatch')}>
            {suggestions.map(user => <li key={user.id}><button type="button"
              onClick={() => addRecipient('to', { name: user.display_name || user.username, addr: `${user.username}@${domain}` })}>
              {user.display_name || user.username} <small>{user.username}@{domain}</small>
            </button></li>)}
          </ul>}
          {showCc && <div className="maildesk-compose-field">
            <label htmlFor="maildesk-cc">{t('mail.compose.cc')}</label>
            <div className="maildesk-recipients">
              {recipientChips('cc')}
              <input id="maildesk-cc" value={ccAddress} placeholder={t('mail.compose.ccPlaceholder')}
                onChange={event => { setCcAddress(event.target.value); setError(''); }}
                onKeyDown={event => {
                  if (event.nativeEvent.isComposing || !['Enter', ',', '，'].includes(event.key)) return;
                  event.preventDefault();
                  if (ccAddress.trim()) addRecipient('cc');
                }} />
            </div>
          </div>}
          <div className="maildesk-compose-field">
            <label htmlFor="maildesk-subject">{t('mail.compose.subject')}</label>
            <input id="maildesk-subject" value={value.subject} placeholder={t('mail.compose.subjectPlaceholder')} maxLength={200}
              onKeyDown={event => { if (event.key === 'Enter') event.preventDefault(); }}
              onChange={event => setValue({ ...value, subject: event.target.value })} />
          </div>
        </div>

        <div className="maildesk-editor-wrap">
          <RichTextEditor
            initialText={draft.body}
            placeholder={t('mail.compose.bodyPlaceholder')}
            ariaLabel={t('mail.compose.bodyAria')}
            disabled={sending}
            onChange={rich => setValue(current => ({ ...current, body: rich.text, bodyHtml: rich.html }))}
            onSubmit={() => void send()}
            tools={<>
              <button type="button" className="maildesk-tool maildesk-tool-text" title={t('mail.compose.insertAttachment')}
                disabled={uploading || sending}
                onMouseDown={event => event.preventDefault()} onClick={() => filePicker.current?.click()}>
                <Icon name="clip" size="sm" />{uploading ? t('mail.compose.uploading') : t('mail.compose.attachment')}
              </button>
              <button type="button" className={`maildesk-tool maildesk-tool-text${showLabels ? ' on' : ''}`} title={t('mail.compose.mailLabels')}
                onMouseDown={event => event.preventDefault()} onClick={() => setShowLabels(current => !current)}>
                <Icon name="tag" size="sm" />{t('mail.compose.labels')}
              </button>
              <input ref={filePicker} type="file" multiple hidden
                onChange={event => { attach(event.target.files); event.target.value = ''; }} />
            </>}
          />
          <div className="maildesk-editor-signature">
            <strong>{signature.name}</strong>
            <span>{signature.addr}</span>
            <small>{t('mail.compose.signatureHint')}</small>
          </div>
        </div>

        {showLabels && <div className="maildesk-label-picker">
          {LABELS.map(label => <button key={label} type="button" className={labels.includes(label) ? 'on' : ''}
            onClick={() => toggleLabel(label)}>{t(label)}</button>)}
        </div>}
        {attachments.length > 0 && <div className="maildesk-attachments">
          {attachments.map((file, index) => <span key={`${file.name}-${index}`}>
            <Icon name="file" size="sm" />{file.name}<small>{formatSize(file.size)}</small>
            <button className="maildesk-action" type="button" aria-label={t('mail.compose.removeAttachment', { name: file.name })}
              onClick={() => setValue(current => ({
                ...current,
                attachments: (current.attachments ?? []).filter((_, position) => position !== index),
              }))}><Icon name="close" size="xs" /></button>
          </span>)}
        </div>}
        {labels.length > 0 && !showLabels && <div className="maildesk-compose-labels">
          {labels.map(label => <span key={label}>{t(label as MessageKey)}</span>)}
        </div>}
      </fieldset>
      {error && <p role="alert" className="maildesk-error">{error}</p>}
      <footer>
        <button className="maildesk-primary" disabled={sending}><Icon name="send" size="sm" />{sending ? t('mail.sending') : t('mail.send')}</button>
        <button className="maildesk-secondary" type="button" disabled={sending} onClick={save}>{t('mail.compose.saveDraft')}</button>
        <button className="maildesk-secondary maildesk-discard" type="button" disabled={sending} onClick={() => {
          if (window.confirm(t('mail.compose.discardConfirm'))) onDiscard();
        }}>{t('mail.compose.discard')}</button>
      </footer>
    </form>
  </dialog>;
}
