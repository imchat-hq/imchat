import { useEffect, useRef, type KeyboardEvent, type ReactNode } from 'react';
import { useI18n, type MessageKey } from '../i18n';
import Icon from './Icons';

/** 富文本内容：正文既要发纯文本（兼容纯邮件客户端），也要发 HTML（保留格式） */
export interface RichText {
  text: string;
  html: string;
}

const FONT_FAMILIES: ReadonlyArray<readonly [string, MessageKey]> = [
  ['default', 'chat.richText.font.default'],
  ['"PingFang SC","Microsoft YaHei",sans-serif', 'chat.richText.font.sans'],
  ['"Songti SC","SimSun",serif', 'chat.richText.font.songti'],
  ['"Heiti SC","SimHei",sans-serif', 'chat.richText.font.heiti'],
  ['Arial,Helvetica,sans-serif', 'chat.richText.font.arial'],
];

const FONT_SIZES = [
  ['2', '12px'],
  ['3', '14px'],
  ['4', '16px'],
  ['5', '18px'],
  ['6', '20px'],
] as const;

const COLORS = ['#0f172a', '#4f46e5', '#0e9f6e', '#d97706', '#e11d48'];

interface Props {
  /** 初始纯文本（草稿回填用）。只在挂载时读取，之后由用户编辑决定 */
  initialText?: string;
  placeholder?: string;
  ariaLabel?: string;
  disabled?: boolean;
  /** 紧凑模式：用在阅读区回复框，工具栏更小 */
  compact?: boolean;
  /** 工具栏右侧的附加动作（附件、标签等），仅写邮件时传入 */
  tools?: ReactNode;
  onChange?: (value: RichText) => void;
  /** ⌘/Ctrl + Enter 触发 */
  onSubmit?: () => void;
}

/**
 * 富文本编辑器：写邮件与阅读区回复共用同一套工具栏和取值口径。
 *
 * 之所以同时产出 text 与 html：发信走 multipart/alternative，纯文本给不支持的客户端，
 * HTML 给支持格式的客户端；只发 HTML 会被部分客户端判为垃圾邮件。
 */
export default function RichTextEditor({
  initialText = '', placeholder, ariaLabel,
  disabled, compact, tools, onChange, onSubmit,
}: Props) {
  const { t } = useI18n();
  const editor = useRef<HTMLDivElement>(null);
  const touched = useRef(false);
  // 点工具栏按钮时浏览器会把焦点移出编辑区，选区随之失效；这里把最后的光标位置存下来
  const savedRange = useRef<Range | null>(null);

  useEffect(() => {
    const node = editor.current;
    if (!node || touched.current) return;
    node.innerText = initialText;
    try {
      // 让 execCommand 生成 style 而不是 <font>，QQ/Outlook 解析更稳
      document.execCommand('styleWithCSS', false, 'true');
    } catch { /* 忽略浏览器差异 */ }
  }, [initialText]);

  function read(): RichText {
    const node = editor.current;
    if (!node) return { text: '', html: '' };
    return { text: node.innerText.replace(/\n+$/, ''), html: node.innerHTML };
  }

  function sync() {
    onChange?.(read());
  }

  /** 记录编辑区内的当前选区（点工具栏前调用，此时选区还没被浏览器清掉） */
  function rememberSelection() {
    const node = editor.current;
    const sel = window.getSelection();
    if (!node || !sel || sel.rangeCount === 0) return;
    const range = sel.getRangeAt(0);
    if (node.contains(range.commonAncestorContainer)) savedRange.current = range.cloneRange();
  }

  /** 把焦点和选区放回编辑区，否则 execCommand 在没有编辑上下文时会被浏览器忽略 */
  function restoreSelection() {
    const node = editor.current;
    if (!node) return;
    node.focus();
    const range = savedRange.current;
    const sel = window.getSelection();
    if (!range || !sel) return;
    sel.removeAllRanges();
    sel.addRange(range);
  }

  function format(command: string, arg?: string) {
    restoreSelection();
    try {
      document.execCommand(command, false, arg);
    } catch { /* 忽略浏览器差异 */ }
    sync();
    rememberSelection();
  }

  function onKeyDown(event: KeyboardEvent<HTMLDivElement>) {
    if (event.key === 'Enter' && !event.nativeEvent.isComposing && (event.metaKey || event.ctrlKey)) {
      event.preventDefault();
      onSubmit?.();
    }
  }

  /**
   * 工具栏按钮一律在 mousedown 里执行：此刻编辑区还握着焦点和选区，execCommand 才生效。
   * 放到 click 里就会晚一步——浏览器已经把焦点移出编辑区，格式命令会被静默忽略。
   */
  function toolMouseDown(command: string, arg?: string) {
    return (event: React.MouseEvent) => {
      event.preventDefault();
      rememberSelection();
      format(command, arg);
    };
  }

  return <div className={`maildesk-editor${compact ? ' maildesk-editor-compact' : ''}`}>
    <div className="maildesk-editor-toolbar" role="toolbar" aria-label={t('chat.richText.toolbar')}>
      <select aria-label={t('chat.richText.font')} defaultValue="default" disabled={disabled} onChange={event => {
        if (event.target.value !== 'default') format('fontName', event.target.value);
      }}>
        {FONT_FAMILIES.map(([font, labelKey]) => <option key={font} value={font}>{t(labelKey)}</option>)}
      </select>
      <select aria-label={t('chat.richText.fontSize')} defaultValue="3" disabled={disabled}
        onChange={event => format('fontSize', event.target.value)}>
        {FONT_SIZES.map(([size, label]) => <option key={size} value={size}>{label}</option>)}
      </select>
      <span className="maildesk-tool-divider" />
      <button type="button" className="maildesk-tool bold" title={t('chat.richText.bold')} aria-label={t('chat.richText.bold')} disabled={disabled}
        onMouseDown={toolMouseDown('bold')}>B</button>
      <button type="button" className="maildesk-tool italic" title={t('chat.richText.italic')} aria-label={t('chat.richText.italic')} disabled={disabled}
        onMouseDown={toolMouseDown('italic')}>I</button>
      <button type="button" className="maildesk-tool underline" title={t('chat.richText.underline')} aria-label={t('chat.richText.underline')} disabled={disabled}
        onMouseDown={toolMouseDown('underline')}>U</button>
      <button type="button" className="maildesk-tool strike" title={t('chat.richText.strike')} aria-label={t('chat.richText.strike')} disabled={disabled}
        onMouseDown={toolMouseDown('strikeThrough')}>S</button>
      <button type="button" className="maildesk-tool" title={t('chat.richText.ul')} aria-label={t('chat.richText.ul')} disabled={disabled}
        onMouseDown={toolMouseDown('insertUnorderedList')}>•</button>
      <button type="button" className="maildesk-tool" title={t('chat.richText.ol')} aria-label={t('chat.richText.ol')} disabled={disabled}
        onMouseDown={toolMouseDown('insertOrderedList')}>1.</button>
      <span className="maildesk-tool-divider" />
      <div className="maildesk-colors" aria-label={t('chat.richText.textColor')}>
        {COLORS.map(color => <button key={color} type="button" className="maildesk-color" disabled={disabled}
          style={{ background: color }} title={t('chat.richText.textColorWithColor', { color })} aria-label={t('chat.richText.textColorWithColor', { color })}
          onMouseDown={toolMouseDown('foreColor', color)} />)}
      </div>
      <span className="maildesk-tool-divider" />
      <button type="button" className="maildesk-tool" title={t('chat.richText.clearFormat')} aria-label={t('chat.richText.clearFormat')} disabled={disabled}
        onMouseDown={toolMouseDown('removeFormat')}>
        <Icon name="close" size="xs" />
      </button>
      {tools}
    </div>
    <div ref={editor} className="maildesk-editor-body" contentEditable={!disabled} suppressContentEditableWarning
      role="textbox" aria-multiline="true" aria-label={ariaLabel ?? t('chat.richText.ariaLabel')} data-placeholder={placeholder ?? t('chat.richText.placeholder')}
      onInput={() => { touched.current = true; rememberSelection(); sync(); }}
      onKeyUp={rememberSelection} onMouseUp={rememberSelection} onBlur={rememberSelection}
      onKeyDown={onKeyDown} />
  </div>;
}
