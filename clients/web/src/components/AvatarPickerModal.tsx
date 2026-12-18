/**
 * 头像选择器：默认颜色（色板 + 自动哈希色）/ 系统预置（动漫·温柔可爱·美女·魅力·帅哥·强壮·风景·卡通）/ 自定义上传。
 *
 * 选择结果 = { avatar, color }：avatar 为图片 src（'' = 字母头像），
 * color 为底色（'' = 按名字哈希取色）。点击确定回填个人中心表单，随表单一起保存。
 * 上传图前端裁剪为 256×256（居中 cover）转 dataURL，服务端有大小上限校验。
 */
import { useRef, useState, type DragEvent } from 'react';
import Avatar from './Avatar';
import { Button, Dialog } from '../ui';
import { AV_COLORS } from './avatarColor';
import { useI18n, type MessageKey } from '../i18n';

export interface AvatarSelection {
  avatar: string;
  color: string;
}

interface Props {
  /** 预览种子（显示名） */
  name: string;
  /** 当前选择（打开时高亮） */
  value: AvatarSelection;
  onApply: (sel: AvatarSelection) => void;
  onClose: () => void;
}

const TABS = [
  { id: 'color', labelKey: 'contacts.avatar.tab.color' },
  { id: 'anime', labelKey: 'contacts.avatar.tab.anime' },
  { id: 'cute', labelKey: 'contacts.avatar.tab.cute' },
  { id: 'beauty', labelKey: 'contacts.avatar.tab.beauty' },
  { id: 'glamour', labelKey: 'contacts.avatar.tab.glamour' },
  { id: 'handsome', labelKey: 'contacts.avatar.tab.handsome' },
  { id: 'strong', labelKey: 'contacts.avatar.tab.strong' },
  { id: 'scenery', labelKey: 'contacts.avatar.tab.scenery' },
  { id: 'cartoon', labelKey: 'contacts.avatar.tab.cartoon' },
  { id: 'upload', labelKey: 'contacts.avatar.tab.upload' },
] as const satisfies ReadonlyArray<{ id: string; labelKey: MessageKey }>;

type TabId = (typeof TABS)[number]['id'];

/** 按 `前缀-01` 到 `前缀-N` 生成预置头像路径 */
const preset = (prefix: string, count: number): string[] =>
  Array.from({ length: count }, (_, i) => `/avatars/${prefix}-${String(i + 1).padStart(2, '0')}.png`);

/** 系统预置头像（public/avatars/ 构建产物，共 59 张） */
const PRESETS: Record<string, string[]> = {
  anime: preset('anime', 6),
  cute: preset('cute', 10),
  beauty: preset('beauty', 5),
  glamour: preset('glamour', 10),
  handsome: preset('handsome', 10),
  strong: preset('strong', 10),
  scenery: preset('scenery', 4),
  cartoon: preset('cartoon', 4),
};

const MAX_UPLOAD = 5 * 1024 * 1024; // 原始文件 ≤5MB（裁剪后 dataURL 远小于服务端上限）

export default function AvatarPickerModal({ name, value, onApply, onClose }: Props) {
  const { t } = useI18n();
  const [tab, setTab] = useState<TabId>('color');
  const [draft, setDraft] = useState<AvatarSelection>(value);
  const [upload, setUpload] = useState<string | null>(null);
  const [err, setErr] = useState('');
  const fileRef = useRef<HTMLInputElement | null>(null);

  /** 读取图片 → 居中裁剪 256×256 → dataURL */
  const handleFile = (file: File | undefined) => {
    setErr('');
    if (!file) return;
    if (!file.type.startsWith('image/')) {
      setErr(t('contacts.avatar.errImageType'));
      return;
    }
    if (file.size > MAX_UPLOAD) {
      setErr(t('contacts.avatar.errTooLarge'));
      return;
    }
    const url = URL.createObjectURL(file);
    const img = new Image();
    img.onload = () => {
      try {
        const canvas = document.createElement('canvas');
        canvas.width = 256;
        canvas.height = 256;
        const ctx = canvas.getContext('2d');
        if (!ctx) throw new Error('canvas');
        const s = Math.min(img.width, img.height);
        ctx.drawImage(img, (img.width - s) / 2, (img.height - s) / 2, s, s, 0, 0, 256, 256);
        const data = canvas.toDataURL('image/png');
        setUpload(data);
        setDraft((d) => ({ ...d, avatar: data }));
      } catch {
        setErr(t('contacts.avatar.errProcess'));
      } finally {
        URL.revokeObjectURL(url);
      }
    };
    img.onerror = () => {
      URL.revokeObjectURL(url);
      setErr(t('contacts.avatar.errDecode'));
    };
    img.src = url;
  };

  const onDrop = (e: DragEvent) => {
    e.preventDefault();
    handleFile(e.dataTransfer.files?.[0]);
  };

  const isPresetOn = (p: string) => draft.avatar === p;
  const colorOn = (c: string) => !draft.avatar && draft.color === c;

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      title={t('contacts.avatar.dialogTitle')}
      className="avpick-dialog"
      footer={
        <div className="avpick-foot">
          <div className="avpick-preview">
            <Avatar name={name} avatar={draft.avatar} color={draft.color || null} size={52} />
            <span>{t('ui.preview')}</span>
          </div>
          <div className="avpick-btns">
            <Button variant="secondary" size="sm" onClick={onClose}>
              {t('ui.cancel')}
            </Button>
            <Button variant="primary" size="sm" onClick={() => onApply(draft)}>
              {t('ui.confirm')}
            </Button>
          </div>
        </div>
      }
    >
        <div className="avpick-tabs" role="tablist">
          {TABS.map((item) => (
            <button
              key={item.id}
              role="tab"
              aria-selected={tab === item.id}
              className={`avpick-tab${tab === item.id ? ' on' : ''}`}
              onClick={() => setTab(item.id)}
            >
              {t(item.labelKey)}
            </button>
          ))}
        </div>

        <div className="avpick-body">
          {tab === 'color' && (
            <div className="avpick-colors">
              <button
                className={`avpick-color auto${colorOn('') ? ' on' : ''}`}
                title={t('contacts.avatar.autoColorTitle')}
                onClick={() => setDraft({ avatar: '', color: '' })}
              >
                <Avatar name={name} size={46} />
                <span>{t('contacts.avatar.auto')}</span>
              </button>
              {AV_COLORS.map((c) => (
                <button
                  key={c}
                  className={`avpick-color${colorOn(c) ? ' on' : ''}`}
                  title={c}
                  style={{ background: c }}
                  onClick={() => setDraft({ avatar: '', color: c })}
                />
              ))}
            </div>
          )}

          {PRESETS[tab] && (
            <div className="avpick-grid">
              {PRESETS[tab].map((p) => (
                <button
                  key={p}
                  className={`avpick-item${isPresetOn(p) ? ' on' : ''}`}
                  onClick={() => setDraft((d) => ({ ...d, avatar: p }))}
                  title={p}
                >
                  <img src={p} alt="" loading="lazy" />
                </button>
              ))}
            </div>
          )}

          {tab === 'upload' && (
            <div className="avpick-upload">
              {upload ? (
                <div className="avpick-up-preview">
                  <img src={upload} alt={t('contacts.avatar.uploadPreviewAlt')} />
                  <div className="avpick-up-ops">
                    <button className="btn ghost sm" onClick={() => fileRef.current?.click()}>
                      {t('contacts.avatar.reselect')}
                    </button>
                    <button
                      className="btn ghost sm"
                      onClick={() => {
                        setUpload(null);
                        setDraft((d) => ({ ...d, avatar: '' }));
                      }}
                    >
                      {t('ui.remove')}
                    </button>
                  </div>
                </div>
              ) : (
                <div
                  className="avpick-drop"
                  onClick={() => fileRef.current?.click()}
                  onDragOver={(e) => e.preventDefault()}
                  onDrop={onDrop}
                >
                  <div className="ad-icon">🖼</div>
                  <div className="ad-main">{t('contacts.avatar.dropHint')}</div>
                  <div className="ad-hint">{t('contacts.avatar.dropSubhint')}</div>
                </div>
              )}
              {err && <div className="avpick-err">{err}</div>}
              <input
                ref={fileRef}
                type="file"
                accept="image/*"
                hidden
                onChange={(e) => {
                  handleFile(e.target.files?.[0]);
                  e.target.value = '';
                }}
              />
            </div>
          )}
        </div>
    </Dialog>
  );
}