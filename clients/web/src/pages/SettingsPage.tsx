/**
 * /settings 路由入口：个人中心已改为全局弹窗（微信式：左菜单 + 右配置，
 * 见 components/SettingsModal.tsx，由 Shell 挂载）。
 *
 * 本组件仅负责按 URL（?tab=xxx）打开弹窗并返回空占位；关闭弹窗后
 * Shell 会自动回到 /chat（/security 深链经此中转到安全标签）。
 */
import { useEffect } from 'react';
import { useSearchParams } from 'react-router-dom';
import { useOpenSettings } from '../components/SettingsModal';

export default function SettingsPage() {
  const { open } = useOpenSettings();
  const [params] = useSearchParams();
  useEffect(() => {
    open(params.get('tab') ?? undefined);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  return null;
}
