/** 独立截图覆盖窗口页面：显示冻结桌面 + 选区/标注工具条 */
import { useEffect, useState } from 'react';
import { setToken } from './api/client';
import { uploadFile } from './api/files';
import { sendMessage } from './api/im';
import { cancelShot, finishShot, getShotConv, getShotPayload, getShotToken, showShotWindow } from './api/tauriBridge';
import ScreenshotEditor from './components/ScreenshotEditor';
import { msg } from './i18n/core';

function stampName(): string {
  const d = new Date();
  const p2 = (n: number) => String(n).padStart(2, '0');
  return `${msg('contacts.shot.fileNamePrefix')}-${d.getFullYear()}${p2(d.getMonth() + 1)}${p2(d.getDate())}-${p2(d.getHours())}${p2(d.getMinutes())}${p2(d.getSeconds())}.png`;
}


export default function ShotOverlayPage() {
  const [src, setSrc] = useState<string | null>(null);
  const [name] = useState(stampName);

  useEffect(() => {
    void (async () => {
      const token = await getShotToken();
      if (token) setToken(token);
      setSrc(await getShotPayload());
    })();
  }, []);

  if (!src) {
    return <div className="shot-loading">{msg('contacts.shot.preparing')}</div>;
  }

  return (
    <ScreenshotEditor
      src={src}
      name={name}
      overlay
      closeOnSend={false}
      onReady={() => void showShotWindow()}
      onClose={() => void cancelShot()}
      onSend={async (blob: Blob) => {
        const conv = localStorage.getItem('eim-shot-conv') || (await getShotConv());
        if (!conv) {
          window.alert(msg('contacts.shot.noConversation'));
          return;
        }
        try {
          const file = new File([blob], name, { type: 'image/png' });
          const meta = await uploadFile(file, undefined, conv);
          await sendMessage(conv, {
            file: { file_id: meta.file_id, name: meta.name, size: meta.size, mime: meta.mime },
          });
          await finishShot(null);
        } catch (e) {
          window.alert(
            msg('contacts.shot.sendFailed', {
              reason: e instanceof Error ? e.message : String(e),
            }),
          );
        }
      }}
    />
  );
}
