/** 位置消息卡片：地点名称 + 地址 + 地图预览，点击在地图中打开 */
import type { LocationPayload } from '../types';
import { useI18n } from '../i18n';

const PI = Math.PI;
const GCJ_A = 6378245.0;
const GCJ_EE = 0.00669342162296594323;

function outOfChina(lat: number, lng: number) {
  return lng < 72.004 || lng > 137.8347 || lat < 0.8293 || lat > 55.8271;
}

function transformLat(x: number, y: number) {
  let ret = -100.0 + 2.0 * x + 3.0 * y + 0.2 * y * y + 0.1 * x * y + 0.2 * Math.sqrt(Math.abs(x));
  ret += ((20.0 * Math.sin(6.0 * x * PI) + 20.0 * Math.sin(2.0 * x * PI)) * 2.0) / 3.0;
  ret += ((20.0 * Math.sin(y * PI) + 40.0 * Math.sin((y / 3.0) * PI)) * 2.0) / 3.0;
  ret += ((160.0 * Math.sin((y / 12.0) * PI) + 320 * Math.sin((y * PI) / 30.0)) * 2.0) / 3.0;
  return ret;
}

function transformLng(x: number, y: number) {
  let ret = 300.0 + x + 2.0 * y + 0.1 * x * x + 0.1 * x * y + 0.1 * Math.sqrt(Math.abs(x));
  ret += ((20.0 * Math.sin(6.0 * x * PI) + 20.0 * Math.sin(2.0 * x * PI)) * 2.0) / 3.0;
  ret += ((20.0 * Math.sin(x * PI) + 40.0 * Math.sin((x / 3.0) * PI)) * 2.0) / 3.0;
  ret += ((150.0 * Math.sin((x / 12.0) * PI) + 300.0 * Math.sin((x / 30.0) * PI)) * 2.0) / 3.0;
  return ret;
}

/** 消息载荷保存 WGS-84，高德地图链接需转换为 GCJ-02 */
function wgs84ToGcj02(lat: number, lng: number): [number, number] {
  if (outOfChina(lat, lng)) return [lat, lng];
  let dLat = transformLat(lng - 105.0, lat - 35.0);
  let dLng = transformLng(lng - 105.0, lat - 35.0);
  const radLat = (lat / 180.0) * PI;
  let magic = Math.sin(radLat);
  magic = 1 - GCJ_EE * magic * magic;
  const sqrtMagic = Math.sqrt(magic);
  dLat = (dLat * 180.0) / (((GCJ_A * (1 - GCJ_EE)) / (magic * sqrtMagic)) * PI);
  dLng = (dLng * 180.0) / ((GCJ_A / sqrtMagic) * Math.cos(radLat) * PI);
  return [lat + dLat, lng + dLng];
}

export default function LocationCard({ location }: { location: LocationPayload }) {
  const { t } = useI18n();
  const name = location.name.trim();
  const address = location.address.trim();
  const label = name || address || t('chat.location.title');
  const [gcjLat, gcjLng] = wgs84ToGcj02(location.lat, location.lng);
  const mapUrl = `https://uri.amap.com/marker?position=${gcjLng},${gcjLat}&name=${encodeURIComponent(label)}`;

  return (
    <a
      className="location-card"
      href={mapUrl}
      target="_blank"
      rel="noopener noreferrer"
      title={t('chat.location.open')}
    >
      <div className="location-title">{t('chat.location.title')}</div>
      {(name || address) && (
        <div className="location-address">
          {name && <div className="location-name">{name}</div>}
          {address && address !== name && <div className="location-detail">{address}</div>}
        </div>
      )}
      <svg className="location-map" viewBox="0 0 210 110" aria-hidden="true">
        <rect width="210" height="110" fill="#EDF3F8" />
        <rect x="138.6" y="8.8" width="56.7" height="30.8" rx="6.3" fill="#CDEBCB" />
        <path
          d="M16.8 0 C33.6 38.5 10.5 66 37.8 110 L63 110 C33.6 68.2 54.6 38.5 37.8 0 Z"
          fill="#A9D6F5"
        />
        <g stroke="#fff" fill="none" strokeLinecap="round">
          <line x1="0" y1="46.2" x2="210" y2="39.6" strokeWidth="5.9" />
          <line x1="0" y1="79.2" x2="210" y2="74.8" strokeWidth="4.2" />
          <line x1="109.2" y1="0" x2="100.8" y2="110" strokeWidth="5" />
          <line x1="168" y1="0" x2="176.4" y2="110" strokeWidth="3.4" />
        </g>
        <ellipse cx="105" cy="62" rx="8.4" ry="3.4" fill="#000" opacity="0.13" />
        <line x1="105" y1="46.2" x2="105" y2="68.2" stroke="#18A96B" strokeWidth="3.4" strokeLinecap="round" />
        <circle cx="105" cy="46.2" r="10.9" fill="#18A96B" />
        <circle cx="105" cy="46.2" r="4.2" fill="#fff" />
      </svg>
    </a>
  );
}
