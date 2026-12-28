import { useEffect, useRef, useState, type DragEvent } from 'react';
import { getBrand, setBrand, type BrandConfig } from '../api';
import Icon from '../components/Icons';
import { useI18n } from '../i18n';
import './BrandPage.css';

const NAME_MAX = 32;
/** 与后端一致：base64 文本 ≤ 400K 字符（约 300KB 二进制） */
const LOGO_MAX_CHARS = 400_000;

/** 内置 LOGO 图形（与原型品牌标识一致） */
function BrandLogoMark({ size = 22 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 1024 1024" aria-hidden="true">
      <path d="M 316 628 L 316 772 Q 316 802 342 785 L 452 628 Z" fill="currentColor" />
      <rect x="196" y="246" width="632" height="404" rx="152" fill="currentColor" />
      <rect x="318" y="366" width="322" height="36" rx="18" fill="#4f8cff" />
      <rect x="318" y="448" width="250" height="36" rx="18" fill="#4f8cff" />
      <rect x="318" y="530" width="178" height="36" rx="18" fill="#4f8cff" />
    </svg>
  );
}

/** 客户端配置：软件名称 / 公司名称 / LOGO（员工端登录页、侧边栏、浏览器标题） */
export default function BrandPage() {
  const { t } = useI18n();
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
      .catch((e) => setError(e instanceof Error ? e.message : t('brand.loadFailed')));
  }, []);

  function readLogo(file: File | undefined) {
    setLogoError('');
    if (!file || !brand) return;
    if (!file.type.startsWith('image/')) {
      setLogoError(t('brand.invalidImageType'));
      return;
    }
    if (file.size > 300 * 1024) {
      setLogoError(t('brand.imageTooLargeSize', { size: (file.size / 1024).toFixed(0) }));
      return;
    }
    const reader = new FileReader();
    reader.onload = () => {
      const dataUrl = String(reader.result || '');
      if (dataUrl.length > LOGO_MAX_CHARS) {
        setLogoError(t('brand.imageTooLarge'));
        return;
      }
      setBrandState({ ...brand, logo: dataUrl });
      setNotice('');
    };
    reader.onerror = () => setLogoError(t('brand.readFailed'));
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
      setNotice(t('brand.savedNotice'));
    } catch (e) {
      setError(e instanceof Error ? e.message : t('brand.saveFailed'));
    } finally {
      setBusy(false);
    }
  }

  if (error && !brand) return <div className="page-error">{error}</div>;
  if (!brand) return <div className="page-center">{t('brand.loading')}</div>;

  const appName = brand.app_name.trim() || t('admin.brandSub');

  return (
    <div className="brand-page">
      <div className="page-head">
        <div>
          <h1>{t('nav.brand')}</h1>
          <p>{t('brandUi.pageDesc')}</p>
        </div>
        <div className="actions">
          <button
            type="button"
            className="btn primary"
            disabled={busy}
            onClick={() => void save()}
          >
            <Icon name="check" size="sm" />
            {busy ? t('brand.saving') : t('brand.save')}
          </button>
        </div>
      </div>
      {notice && <div className="form-notice">{notice}</div>}
      {error && <div className="form-error">{error}</div>}

      <div className="brand-grid">
        {/* ---------- 品牌信息 ---------- */}
        <div className="card">
          <div className="card-head">
            <div>
              <h3>{t('brand.brandInfo')}</h3>
              <div className="sub">{t('brandUi.brandInfoDesc')}</div>
            </div>
          </div>
          <div className="form-grid">
            <div className="field">
              <label>{t('brand.appNameLabel')}</label>
              <input
                className="input"
                value={brand.app_name}
                maxLength={NAME_MAX}
                placeholder={t('admin.brandSub')}
                onChange={(e) => setBrandState({ ...brand, app_name: e.target.value })}
              />
              <span className="hint">{t('brand.appNameExtra')}</span>
            </div>

            <div className="field">
              <label>{t('brand.companyNameLabel')}</label>
              <input
                className="input"
                value={brand.company_name}
                maxLength={NAME_MAX}
                placeholder={t('brand.companyNamePlaceholder')}
                onChange={(e) => setBrandState({ ...brand, company_name: e.target.value })}
              />
              <span className="hint">{t('brandUi.companyNameExtra')}</span>
            </div>

            <div className="field full">
              <label>{t('brand.logoLabel')}</label>
              <div
                className={`upload-box brand-logo-box${dragOver ? ' over' : ''}`}
                onDragOver={(e) => {
                  e.preventDefault();
                  setDragOver(true);
                }}
                onDragLeave={() => setDragOver(false)}
                onDrop={onDrop}
              >
                <span className="pb-logo brand-logo-tile">
                  {brand.logo ? (
                    <img src={brand.logo} alt={t('brand.logoPreviewAlt')} />
                  ) : (
                    <BrandLogoMark />
                  )}
                </span>
                <div className="uf-info">
                  <div className="uf-name">
                    {brand.logo ? t('brand.logoSelected') : t('brandUi.logoDefault')}
                  </div>
                  <div className="hint">{t('brand.uploadHint')}</div>
                </div>
                <div className="uf-actions">
                  <button
                    type="button"
                    className="btn sm"
                    onClick={() => fileRef.current?.click()}
                  >
                    {t('brand.replaceLogo')}
                  </button>
                  <button
                    type="button"
                    className="btn sm danger"
                    onClick={() => {
                      setBrandState({ ...brand, logo: null });
                      setLogoError('');
                    }}
                  >
                    {t('brand.removeLogo')}
                  </button>
                </div>
              </div>
              <span className="hint">{t('brandUi.logoDataHint')}</span>
              {logoError && <div className="form-error brand-logo-error">{logoError}</div>}
            </div>
          </div>
          <div className="cfg-foot">
            <span className="hint">{t('brandUi.footHint')}</span>
            <button
              type="button"
              className="btn primary"
              disabled={busy}
              onClick={() => void save()}
            >
              {busy ? t('brand.saving') : t('brand.save')}
            </button>
          </div>
          <input
            ref={fileRef}
            type="file"
            accept="image/*"
            hidden
            onChange={(e) => readLogo(e.target.files?.[0])}
          />
        </div>

        {/* ---------- 员工端效果预览 ---------- */}
        <div className="card brand-preview-card">
          <div className="card-head">
            <div>
              <h3>{t('brand.previewTitle')}</h3>
              <div className="sub">{t('brand.previewDesc')}</div>
            </div>
          </div>
          <div className="card-body">
            <div className="preview-brand">
              <div className="pb-top">
                <span className="pb-logo">
                  {brand.logo ? <img src={brand.logo} alt="" /> : <BrandLogoMark />}
                </span>
                <div className="pb-title">
                  <b>{appName}</b>
                  {brand.company_name.trim() && <span>{brand.company_name.trim()}</span>}
                </div>
              </div>
              <div className="pb-welcome">
                {t('brandUi.previewWelcome', { name: appName })}
              </div>
              <div className="pb-login">
                <input
                  className="input"
                  placeholder={t('login.username')}
                  readOnly
                  tabIndex={-1}
                />
                <input
                  className="input"
                  type="password"
                  placeholder={t('login.password')}
                  readOnly
                  tabIndex={-1}
                />
                <div className="pb-btn">{t('brandUi.previewLogin')}</div>
              </div>
              <div className="pb-caption">
                {t('brand.browserTitleSync', { name: appName })}
              </div>
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}
