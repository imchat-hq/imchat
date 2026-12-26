import { useEffect, useRef, useState, type DragEvent } from 'react';
import { Button, Card, Form, Input, Space } from 'antd';
import { getBrand, setBrand, type BrandConfig } from '../api';
import { useI18n } from '../i18n';

const NAME_MAX = 32;
/** 与后端一致：base64 文本 ≤ 400K 字符（约 300KB 二进制） */
const LOGO_MAX_CHARS = 400_000;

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
  const nameLen = [...brand.app_name].length;
  const companyLen = [...brand.company_name].length;

  return (
    <div>
      <h2 className="page-title">{t('nav.brand')}</h2>
      <p className="page-desc">{t('brand.pageDesc')}</p>
      {notice && <div className="form-notice">{notice}</div>}
      {error && <div className="form-error">{error}</div>}

      <div className="brand-grid">
        {/* ---------- 品牌信息 ---------- */}
        <Card title={t('brand.brandInfo')}>
          <div className="section-desc">{t('brand.brandInfoDesc')}</div>

          <Form layout="vertical">
            <Form.Item
              label={
                <span>
                  {t('brand.appNameLabel')} <span className="char-count">{nameLen}/{NAME_MAX}</span>
                </span>
              }
              extra={t('brand.appNameExtra')}
            >
              <Input
                value={brand.app_name}
                maxLength={NAME_MAX}
                placeholder={t('admin.brandSub')}
                onChange={(e) => setBrandState({ ...brand, app_name: e.target.value })}
              />
            </Form.Item>

            <Form.Item
              label={
                <span>
                  {t('brand.companyNameLabel')} <span className="char-count">{companyLen}/{NAME_MAX}</span>
                </span>
              }
              extra={t('brand.companyNameExtra')}
            >
              <Input
                value={brand.company_name}
                maxLength={NAME_MAX}
                placeholder={t('brand.companyNamePlaceholder')}
                onChange={(e) => setBrandState({ ...brand, company_name: e.target.value })}
              />
            </Form.Item>

            <Form.Item label={t('brand.logoLabel')}>
              {brand.logo ? (
                <div className="upload-filled">
                  <div className="uf-preview">
                    <img src={brand.logo} alt={t('brand.logoPreviewAlt')} />
                  </div>
                  <div className="uf-info">
                    <div className="uf-name">{t('brand.logoSelected')}</div>
                    <div className="form-sub">PNG / JPG / SVG，≤300KB</div>
                  </div>
                  <Space className="uf-actions">
                    <Button size="small" onClick={() => fileRef.current?.click()}>
                      {t('brand.replaceLogo')}
                    </Button>
                    <Button
                      size="small"
                      onClick={() => {
                        setBrandState({ ...brand, logo: null });
                        setLogoError('');
                      }}
                    >
                      {t('brand.removeLogo')}
                    </Button>
                  </Space>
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
                  <div className="uz-main">{t('brand.uploadMain')}</div>
                  <div className="uz-hint">{t('brand.uploadHint')}</div>
                </div>
              )}
              {logoError && <div className="form-error" style={{ margin: '8px 0 0' }}>{logoError}</div>}
            </Form.Item>

            <Button type="primary" loading={busy} onClick={save}>
              {busy ? t('brand.saving') : t('brand.save')}
            </Button>
          </Form>

          <input
            ref={fileRef}
            type="file"
            accept="image/*"
            hidden
            onChange={(e) => readLogo(e.target.files?.[0])}
          />
        </Card>

        {/* ---------- 效果预览 ---------- */}
        <div className="card section-card">
          <div className="section-title">{t('brand.previewTitle')}</div>
          <div className="section-desc">{t('brand.previewDesc')}</div>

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
                  <div className="bm-btn">{t('login.submit')}</div>
                </div>
              </div>
            </div>
          </div>
          <div className="bm-caption">{t('brand.browserTitleSync', { name: appName })}</div>
        </div>
      </div>
    </div>
  );
}