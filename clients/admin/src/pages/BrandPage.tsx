import { useEffect, useRef, useState, type DragEvent } from 'react';
import { getBrand, setBrand, type BrandConfig } from '../api';

const NAME_MAX = 32;
/** 与后端一致：base64 文本 ≤ 400K 字符（约 300KB 二进制） */
const LOGO_MAX_CHARS = 400_000;

/** 客户端配置：软件名称 / 公司名称 / LOGO（员工端登录页、侧边栏、浏览器标题） */
export default function BrandPage() {
  const [brand, setBrandState] = useState<BrandConfig | null>(null);
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [busy, setBusy] = useState(false);
  const [logoError, setLogoError] = useState('');
  const [dragOver, setDragOver] = useState(false);
  const fileRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    getBrand()
      .then(setBrandState)
      .catch((e) => setError(e instanceof Error ? e.message : '加载失败'));
  }, []);

  function readLogo(file: File | undefined) {
    setLogoError('');
    if (!file || !brand) return;
    if (!file.type.startsWith('image/')) {
      setLogoError('请选择图片文件（PNG / JPG / SVG 等）');
      return;
    }
    if (file.size > 300 * 1024) {
      setLogoError(`图片过大（${(file.size / 1024).toFixed(0)}KB），请控制在 300KB 以内`);
      return;
    }
    const reader = new FileReader();
    reader.onload = () => {
      const dataUrl = String(reader.result || '');
      if (dataUrl.length > LOGO_MAX_CHARS) {
        setLogoError('图片过大，请控制在 300KB 以内');
        return;
      }
      setBrandState({ ...brand, logo: dataUrl });
      setNotice('');
    };
    reader.onerror = () => setLogoError('读取文件失败，请重试');
    reader.readAsDataURL(file);
    if (fileRef.current) fileRef.current.value = '';
  }

  function onDrop(e: DragEvent) {
    e.preventDefault();
    setDragOver(false);
    readLogo(e.dataTransfer.files?.[0]);
  }

  async function save() {
    if (!brand) return;
    setBusy(true);
    setError('');
    setNotice('');
    setLogoError('');
    try {
      const next = await setBrand({
        app_name: brand.app_name,
        company_name: brand.company_name,
        // 空串 = 移除 LOGO；字符串 = 设置
        logo: brand.logo ?? '',
      });
      setBrandState(next);
      setNotice('已保存，员工端刷新后生效（登录页 / 侧边栏 / 浏览器标题）');
    } catch (e) {
      setError(e instanceof Error ? e.message : '保存失败');
    } finally {
      setBusy(false);
    }
  }

  if (error && !brand) return <div className="page-error">{error}</div>;
  if (!brand) return <div className="page-center">加载中…</div>;

  const appName = brand.app_name.trim() || '企业通讯助手';
  const nameLen = [...brand.app_name].length;
  const companyLen = [...brand.company_name].length;

  return (
    <div>
      <h2 className="page-title">客户端配置</h2>
      <p className="page-desc">
        自定义员工端客户端的品牌信息。保存后员工端登录页、侧边栏与浏览器标题即时更新，
        无需重启服务。
      </p>
      {notice && <div className="form-notice">{notice}</div>}
      {error && <div className="form-error">{error}</div>}

      <div className="brand-grid">
        {/* ---------- 品牌信息 ---------- */}
        <div className="card section-card">
          <div className="section-title">品牌信息</div>
          <div className="section-desc">
            显示名称与图标将应用于员工端登录页、侧边栏导航与浏览器标题/图标。
          </div>

          <div className="form-row" style={{ flexDirection: 'column', alignItems: 'stretch' }}>
            <label className="form-field">
              <span className="form-label">
                软件名称
                <span className="char-count">
                  {nameLen}/{NAME_MAX}
                </span>
              </span>
              <input
                className="input"
                value={brand.app_name}
                maxLength={NAME_MAX}
                placeholder="企业通讯助手"
                onChange={(e) => setBrandState({ ...brand, app_name: e.target.value })}
              />
              <span className="form-sub">1~32 字；留空保存将提示错误</span>
            </label>
          </div>

          <div className="form-row" style={{ flexDirection: 'column', alignItems: 'stretch' }}>
            <label className="form-field">
              <span className="form-label">
                公司名称
                <span className="char-count">
                  {companyLen}/{NAME_MAX}
                </span>
              </span>
              <input
                className="input"
                value={brand.company_name}
                maxLength={NAME_MAX}
                placeholder="选填，如：星辰科技有限公司"
                onChange={(e) => setBrandState({ ...brand, company_name: e.target.value })}
              />
              <span className="form-sub">显示在登录页软件名称下方</span>
            </label>
          </div>

          <div className="form-field" style={{ padding: '14px 0', borderTop: '1px solid var(--line)' }}>
            <span className="form-label">软件 LOGO</span>
            {brand.logo ? (
              <div className="upload-filled">
                <div className="uf-preview">
                  <img src={brand.logo} alt="LOGO 预览" />
                </div>
                <div className="uf-info">
                  <div className="uf-name">已选择自定义 LOGO</div>
                  <div className="form-sub">PNG / JPG / SVG，≤300KB</div>
                </div>
                <div className="uf-actions">
                  <button type="button" className="btn btn-sm" onClick={() => fileRef.current?.click()}>
                    更换
                  </button>
                  <button
                    type="button"
                    className="btn btn-ghost btn-sm"
                    onClick={() => {
                      setBrandState({ ...brand, logo: null });
                      setLogoError('');
                    }}
                  >
                    移除
                  </button>
                </div>
              </div>
            ) : (
              <div
                className={`upload-zone${dragOver ? ' over' : ''}`}
                role="button"
                tabIndex={0}
                onClick={() => fileRef.current?.click()}
                onKeyDown={(e) => {
                  if (e.key === 'Enter' || e.key === ' ') fileRef.current?.click();
                }}
                onDragOver={(e) => {
                  e.preventDefault();
                  setDragOver(true);
                }}
                onDragLeave={() => setDragOver(false)}
                onDrop={onDrop}
              >
                <div className="uz-icon">🖼</div>
                <div className="uz-main">点击上传，或拖拽图片到此处</div>
                <div className="uz-hint">PNG / JPG / SVG，≤300KB；不上传则使用内置图标</div>
              </div>
            )}
            {logoError && <div className="form-error" style={{ margin: '8px 0 0' }}>{logoError}</div>}
            <input
              ref={fileRef}
              type="file"
              accept="image/*"
              hidden
              onChange={(e) => readLogo(e.target.files?.[0])}
            />
          </div>

          <div className="form-actions">
            <button type="button" className="btn btn-primary" disabled={busy} onClick={save}>
              {busy ? '保存中…' : '保存'}
            </button>
          </div>
        </div>

        {/* ---------- 效果预览 ---------- */}
        <div className="card section-card">
          <div className="section-title">员工端效果预览</div>
          <div className="section-desc">实时预览登录页与侧边栏的品牌呈现。</div>

          <div className="browser-mock">
            <div className="bm-bar">
              <span className="bm-dot" style={{ background: '#ff5f57' }} />
              <span className="bm-dot" style={{ background: '#febc2e' }} />
              <span className="bm-dot" style={{ background: '#28c840' }} />
              <span className="bm-url">eim.corp.example/login</span>
            </div>
            <div className="bm-body">
              <div className="bm-rail">
                <div className="bm-rail-logo">
                  {brand.logo ? <img src={brand.logo} alt="" /> : 'IM'}
                </div>
                <div className="bm-rail-ic on" />
                <div className="bm-rail-ic" />
                <div className="bm-rail-ic" />
              </div>
              <div className="bm-main">
                <div className="bm-login">
                  <div className="bm-login-logo">
                    {brand.logo ? <img src={brand.logo} alt="" /> : 'IM'}
                  </div>
                  <div className="bm-login-title">{appName}</div>
                  {brand.company_name.trim() && (
                    <div className="bm-login-company">{brand.company_name.trim()}</div>
                  )}
                  <div className="bm-field" />
                  <div className="bm-field" />
                  <div className="bm-btn">登 录</div>
                </div>
              </div>
            </div>
          </div>
          <div className="bm-caption">浏览器标题同步为「{appName}」</div>
        </div>
      </div>
    </div>
  );
}