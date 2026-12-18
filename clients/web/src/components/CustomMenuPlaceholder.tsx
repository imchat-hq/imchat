/**
 * 自定义菜单路由占位页：管理后台「菜单管理」新增的菜单（如 /crm）
 * 在前端尚未实现对应页面时落到这里——按路由反查菜单名/图标展示占位内容。
 */
import { useEffect, useState } from 'react';
import { useLocation } from 'react-router-dom';
import ModulePlaceholder from './ModulePlaceholder';
import { fetchModules } from '../api/modules';
import { useI18n } from '../i18n';

export default function CustomMenuPlaceholder() {
  const { t } = useI18n();
  const { pathname } = useLocation();
  const [mod, setMod] = useState<{ label: string; icon: string; description: string } | null>(
    null,
  );

  useEffect(() => {
    let cancelled = false;
    fetchModules()
      .then((mods) => {
        if (!cancelled) setMod(mods.find((m) => m.route === pathname) ?? null);
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, [pathname]);

  return (
    <ModulePlaceholder
      title={mod?.label ?? t('ui.modulePageTitle')}
      iconName={mod?.icon ?? 'toolbox'}
      desc={mod?.description || t('ui.customMenuDesc')}
      features={[t('ui.customMenuFeature1'), t('ui.customMenuFeature2')]}
    />
  );
}