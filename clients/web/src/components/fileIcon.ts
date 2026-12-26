/** 按 MIME/扩展名选文件图标（上传气泡与文件卡片共用，保证一致） */
export function fileIcon(name: string, mime: string): string {
  if (mime.startsWith('image/')) return 'image';
  if (mime.startsWith('video/')) return 'video';
  const ext = name.split('.').pop()?.toLowerCase() ?? '';
  if (['zip', 'rar', '7z', 'gz', 'tgz'].includes(ext)) return 'folder';
  return 'file';
}
