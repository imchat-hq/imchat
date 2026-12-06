/**
 * 头像选择器：默认颜色（色板 + 自动哈希色）/ 系统预置（动漫·美女·帅哥·风景·卡通）/ 自定义上传。
 *
 * 选择结果 = { avatar, color }：avatar 为图片 src（'' = 字母头像），
 * color 为底色（'' = 按名字哈希取色）。点击确定回填个人中心表单，随表单一起保存。
 * 上传图前端裁剪为 256×256（居中 cover）转 dataURL，服务端有大小上限校验。
 */
import { useRef, useState, type DragEvent } from 'react';
import Avatar from './Avatar';
import Icon from './Icons';
import { AV_COLORS } from './avatarColor';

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
  { id: 'color', label: '默认颜色' },
  { id: 'anime', label: '动漫' },
  { id: 'beauty', label: '美女' },
  { id: 'handsome', label: '帅哥' },
  { id: 'scenery', label: '风景' },
  { id: 'cartoon', label: '卡通' },
  { id: 'upload', label: '上传' },
] as const;

type TabId = (typeof TABS)[number]['id'];

/** 系统预置头像（public/avatars/ 构建产物，共 24 张） */
const PRESETS: Record<string, string[]> = {
  anime: ['anime-01', 'anime-02', 'anime-03', 'anime-04', 'anime-05', 'anime-06'].map(
    (n) => `/avatars/${n}.png`,
  ),
  beauty: ['beauty-01', 'beauty-02', 'beauty-03', 'beauty-04', 'beauty-05'].map(
    (n) => `/avatars/${n}.png`,
  ),
  handsome: ['handsome-01', 'handsome-02', 'handsome-03', 'handsome-04', 'handsome-05'].map(
    (n) => `/avatars/${n}.png`,
  ),
  scenery: ['scenery-01', 'scenery-02', 'scenery-03', 'scenery-04'].map(
    (n) => `/avatars/${n}.png`,
  ),
  cartoon: ['cartoon-01', 'cartoon-02', 'cartoon-03', 'cartoon-04'].map(
    (n) => `/avatars/${n}.png`,
  ),
};

const MAX_UPLOAD = 5 * 1024 * 1024; // 原始文件 ≤5MB（裁剪后 dataURL 远小于服务端上限）

export default function AvatarPickerModal({ name, value, onApply, onClose }: Props) {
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
      setErr('请选择图片文件（PNG / JPG / WebP 等）');
      return;
    }
    if (file.size > MAX_UPLOAD) {
      setErr('图片不能超过 5MB');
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
        setErr('图片处理失败，请换一张试试');
      } finally {
        URL.revokeObjectURL(url);
      }
    };
    img.onerror = () => {
      URL.revokeObjectURL(url);
      setErr('图片解析失败，请换一张试试');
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
    <div className="modal-mask" onClick={onClose}>
      <div className="modal avpick-modal" onClick={(e) => e.stopPropagation()}>
        <div className="modal-header">
          <span>更换头像</span>
          <button onClick={onClose} title="关闭">
            <Icon name="close" size="sm" />
          </button>
        </div>

        <div className="avpick-tabs" role="tablist">
          {TABS.map((t) => (
            <button
              key={t.id}
              role="tab"
              aria-selected={tab === t.id}
              className={`avpick-tab${tab === t.id ? ' on' : ''}`}
              onClick={() => setTab(t.id)}
            >
              {t.label}
            </button>
          ))}
        </div>

        <div className="avpick-body">
          {tab === 'color' && (
            <div className="avpick-colors">
              <button
                className={`avpick-color auto${colorOn('') ? ' on' : ''}`}
                title="自动（按名字哈希取色，即当前默认）"
                onClick={() => setDraft({ avatar: '', color: '' })}
              >
                <Avatar name={name} size={46} />
                <span>自动</span>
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
                  <img src={upload} alt="上传预览" />
                  <div className="avpick-up-ops">
                    <button className="btn ghost sm" onClick={() => fileRef.current?.click()}>
                      重新选择
                    </button>
                    <button
                      className="btn ghost sm"
                      onClick={() => {
                        setUpload(null);
                        setDraft((d) => ({ ...d, avatar: '' }));
                      }}
                    >
                      移除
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
                  <div className="ad-main">点击上传，或拖拽图片到此处</div>
                  <div className="ad-hint">自动居中裁剪为 256×256，支持 PNG / JPG 等</div>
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

        <div className="avpick-foot">
          <div className="avpick-preview">
            <Avatar name={name} avatar={draft.avatar} color={draft.color || null} size={52} />
            <span>预览</span>
          </div>
          <div className="avpick-btns">
            <button className="btn ghost sm" onClick={onClose}>
              取消
            </button>
            <button className="btn sm" onClick={() => onApply(draft)}>
              确定
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}