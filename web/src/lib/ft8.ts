/** FT8 stations: distances, sorting and the wording around them. */
import type { Device, Observer } from './api';

const RAD = Math.PI / 180;
const EARTH_KM = 6371;

export interface Path {
  km: number;
  /** Initial bearing from home, degrees from true north. */
  bearing: number;
}

/** Great-circle distance and bearing between two places. */
export function path(aLat: number, aLon: number, bLat: number, bLon: number): Path {
  const [p1, p2, dl] = [aLat * RAD, bLat * RAD, (bLon - aLon) * RAD];
  const h = Math.sin((p2 - p1) / 2) ** 2 + Math.cos(p1) * Math.cos(p2) * Math.sin(dl / 2) ** 2;
  const y = Math.sin(dl) * Math.cos(p2);
  const x = Math.cos(p1) * Math.sin(p2) - Math.sin(p1) * Math.cos(p2) * Math.cos(dl);
  return { km: 2 * EARTH_KM * Math.asin(Math.min(1, Math.sqrt(h))), bearing: (Math.atan2(y, x) / RAD + 360) % 360 };
}

/** Points along the great circle from a to b, split where it crosses the antimeridian. */
export function arc(aLat: number, aLon: number, bLat: number, bLon: number, steps = 64): [number, number][][] {
  const xyz = (lat: number, lon: number) => [
    Math.cos(lat * RAD) * Math.cos(lon * RAD),
    Math.cos(lat * RAD) * Math.sin(lon * RAD),
    Math.sin(lat * RAD),
  ];
  const a = xyz(aLat, aLon);
  const b = xyz(bLat, bLon);
  const w = path(aLat, aLon, bLat, bLon).km / EARTH_KM;
  if (w < 1e-6 || Math.PI - w < 1e-6) return [];
  const segs: [number, number][][] = [[]];
  let last: number | null = null;
  for (let i = 0; i <= steps; i++) {
    const f = i / steps;
    const [ka, kb] = [Math.sin((1 - f) * w) / Math.sin(w), Math.sin(f * w) / Math.sin(w)];
    const [x, y, z] = a.map((v, k) => ka * v + kb * b[k]);
    const lon = Math.atan2(y, x) / RAD;
    if (last !== null && Math.abs(lon - last) > 180) segs.push([]);
    segs[segs.length - 1].push([Math.atan2(z, Math.hypot(x, y)) / RAD, lon]);
    last = lon;
  }
  return segs;
}

export function fromHome(d: Device, home: Observer | null): Path | null {
  if (!home || d.lat === null || d.lon === null) return null;
  return path(home.lat_deg, home.lon_deg, d.lat, d.lon);
}

/** Locators are only good to about 100 km, so round to match. */
export function kmText(km: number): string {
  if (km < 100) return 'under 100 km';
  return `${(Math.round(km / 10) * 10).toLocaleString()} km`;
}

export function compass(deg: number): string {
  return ['N', 'NE', 'E', 'SE', 'S', 'SW', 'W', 'NW'][Math.round(deg / 45) % 8];
}

/** What a station last sent, as stored with it. */
export interface Ft8Data {
  message?: string;
  band?: string;
  snr?: number;
  grid?: string;
}

export const ft8Data = (d: Device) => d.last_data as Ft8Data;

export function snrText(snr: number | undefined): string {
  return snr === undefined ? '' : `${snr > 0 ? '+' : snr < 0 ? '−' : ''}${Math.abs(snr)} dB`;
}

/** Our clock is this far out (s) before it's worth a warning: FT8 stops decoding at about 2 s. */
export const CLOCK_WARN = 1;
