// Tyre pressures for the dashboard's vehicle view: units, readings from rtl_433
// TPMS sensors, and the warning levels. Pressures are kept in kPa everywhere
// and only converted for display and entry.
import type { Car, Device, Json, TpmsThresholds, Tyre, VehicleKind, Wheel } from './api';

export const VEHICLE_KINDS: { id: VehicleKind; label: string }[] = [
  { id: 'car', label: 'Car' },
  { id: 'suv', label: 'SUV / 4x4' },
  { id: 'van', label: 'Van' },
  { id: 'pickup', label: 'Pickup' },
  { id: 'truck', label: 'Truck' },
];

/** Body colours to pick from, named as the DVLA names them. */
export const VEHICLE_COLOURS: { name: string; hex: string }[] = [
  { name: 'White', hex: '#f2f2f0' },
  { name: 'Silver', hex: '#b9bcc0' },
  { name: 'Grey', hex: '#6d7176' },
  { name: 'Black', hex: '#202124' },
  { name: 'Blue', hex: '#2456a6' },
  { name: 'Red', hex: '#c0262d' },
  { name: 'Maroon', hex: '#6e1a24' },
  { name: 'Green', hex: '#2f6b3a' },
  { name: 'Yellow', hex: '#f2c418' },
  { name: 'Orange', hex: '#e8711e' },
  { name: 'Brown', hex: '#6b4a2f' },
  { name: 'Beige', hex: '#d8c7a1' },
  { name: 'Bronze', hex: '#a06a35' },
  { name: 'Gold', hex: '#c9a54a' },
  { name: 'Purple', hex: '#5e3a8c' },
  { name: 'Pink', hex: '#e58fb4' },
  { name: 'Turquoise', hex: '#2aa3a3' },
  { name: 'Cream', hex: '#efe6c8' },
];

/** A DVLA colour name ("BLUE", "SILVER") as a swatch, if it's one we know. */
export function colourFromName(name: string | null | undefined): string | null {
  const n = name?.trim().toLowerCase();
  return VEHICLE_COLOURS.find((c) => c.name.toLowerCase() === n)?.hex ?? null;
}

/** Whether dark text/lines read better than light ones on a colour. */
export function isLight(hex: string): boolean {
  const n = parseInt(hex.slice(1), 16);
  const [r, g, b] = [(n >> 16) & 255, (n >> 8) & 255, n & 255];
  return 0.299 * r + 0.587 * g + 0.114 * b > 150;
}

export function vehicleKind(c: Car): VehicleKind {
  return VEHICLE_KINDS.some((k) => k.id === c.kind) ? (c.kind as VehicleKind) : 'car';
}

export type PressureUnit = 'psi' | 'kpa' | 'bar';

export const UNITS: { id: PressureUnit; label: string; digits: number; step: number }[] = [
  { id: 'psi', label: 'PSI', digits: 1, step: 0.5 },
  { id: 'kpa', label: 'kPa', digits: 0, step: 5 },
  { id: 'bar', label: 'bar', digits: 2, step: 0.05 },
];

/** kPa in one unit. */
const KPA_PER: Record<PressureUnit, number> = { psi: 6.894757, kpa: 1, bar: 100 };

export const DEFAULT_THRESHOLDS: TpmsThresholds = { amber_pct: 10, red_pct: 20, stale_min: 30 };

export const WHEELS: { id: Wheel; label: string; long: string }[] = [
  { id: 'fl', label: 'FL', long: 'Front left' },
  { id: 'fr', label: 'FR', long: 'Front right' },
  { id: 'rl', label: 'RL', long: 'Rear left' },
  { id: 'rr', label: 'RR', long: 'Rear right' },
  { id: 'spare', label: 'Spare', long: 'Spare' },
];

export function toKpa(value: number, unit: PressureUnit): number {
  return value * KPA_PER[unit];
}

export function fromKpa(kpa: number, unit: PressureUnit): number {
  return kpa / KPA_PER[unit];
}

export function unitInfo(unit: PressureUnit) {
  return UNITS.find((u) => u.id === unit) ?? UNITS[0];
}

/** "32.5" (psi), "224" (kPa), "2.24" (bar): the number only. */
export function formatPressure(kpa: number, unit: PressureUnit): string {
  return fromKpa(kpa, unit).toFixed(unitInfo(unit).digits);
}

/** A pressure as typed in the unit's usual precision (for form fields). */
export function entryValue(kpa: number, unit: PressureUnit): number {
  return Number(formatPressure(kpa, unit));
}

const UNIT_PREF = 'sdr.tpms.unit';

export function loadUnit(): PressureUnit {
  try {
    const v = localStorage.getItem(UNIT_PREF);
    if (v === 'psi' || v === 'kpa' || v === 'bar') return v;
  } catch {
    /* storage blocked */
  }
  return 'psi';
}

export function saveUnit(u: PressureUnit) {
  try {
    localStorage.setItem(UNIT_PREF, u);
  } catch {
    /* storage blocked */
  }
}

/** Tyre pressure in kPa from an rtl_433 packet, whatever unit it came in.
 * (hPa is left out: that's a barometer, not a tyre.) */
export function readingKpa(data: Json): number | null {
  const n = (k: string) => (typeof data[k] === 'number' && Number.isFinite(data[k]) ? (data[k] as number) : null);
  const kpa = n('pressure_kPa');
  if (kpa !== null) return kpa;
  const psi = n('pressure_PSI');
  if (psi !== null) return toKpa(psi, 'psi');
  const bar = n('pressure_bar');
  if (bar !== null) return toKpa(bar, 'bar');
  return null;
}

export function readingTempC(data: Json): number | null {
  if (typeof data.temperature_C === 'number') return data.temperature_C;
  if (typeof data.temperature_F === 'number') return ((data.temperature_F - 32) * 5) / 9;
  return null;
}

/** A device that looks like a tyre sensor. */
export function isTpms(d: Device): boolean {
  return d.kind === 'TPMS' || readingKpa(d.last_data) !== null;
}

/** The heard device a tyre's sensor is, if any (most recently heard first). */
export function matchDevice(tyre: Tyre | undefined, devices: Device[]): Device | null {
  const id = tyre?.sensor?.toLowerCase();
  if (!id) return null;
  let best: Device | null = null;
  for (const d of devices) {
    if (d.dev_id?.toLowerCase() !== id) continue;
    if (tyre?.model && d.model !== tyre.model) continue;
    if (!best || d.last_seen > best.last_seen) best = d;
  }
  return best;
}

/** Which car and tyre a heard sensor is fitted to, if any. */
export function fittedTo(d: Device, cars: Car[]): { car: Car; wheel: (typeof WHEELS)[number] } | null {
  const id = d.dev_id?.toLowerCase();
  if (!id) return null;
  for (const car of cars) {
    for (const w of WHEELS) {
      const t = car.tyres[w.id];
      if (t?.sensor?.toLowerCase() === id && (!t.model || t.model === d.model)) return { car, wheel: w };
    }
  }
  return null;
}

/** "Toyota (GU15 RUO), front left". */
export function fittedText(f: { car: Car; wheel: (typeof WHEELS)[number] }): string {
  const where = f.wheel.id === 'spare' ? 'spare' : f.wheel.long.toLowerCase();
  return `${f.car.name}${f.car.reg ? ` (${f.car.reg})` : ''}, ${where}`;
}

export interface PressurePoint {
  t: number;
  kpa: number;
}

/** Tyre pressures from a device's events (newest first, as the API gives them). */
export function pressurePoints(events: { ts: number; data: Json }[]): PressurePoint[] {
  const out: PressurePoint[] = [];
  for (const e of events) {
    const kpa = readingKpa(e.data);
    if (kpa !== null) out.push({ t: e.ts, kpa });
  }
  return out;
}

/** Where a sensor's high and low start: the window start, or its reset if later. */
export function rangeStart(windowStart: number, rangeFrom: number | null | undefined): number {
  return Math.max(windowStart, rangeFrom ?? 0);
}

/** Highest and lowest pressure since `since`, with when each was; null with no readings. */
export function pressureRange(points: PressurePoint[], since: number): { lo: PressurePoint; hi: PressurePoint } | null {
  let lo: PressurePoint | null = null;
  let hi: PressurePoint | null = null;
  for (const p of points) {
    if (p.t < since) continue;
    if (!lo || p.kpa < lo.kpa) lo = p;
    if (!hi || p.kpa > hi.kpa) hi = p;
  }
  return lo && hi ? { lo, hi } : null;
}

/** Recommended pressure for a tyre (kPa): its own, else its axle's; the spare
 * goes by the rear axle unless given one. */
export function recommendedKpa(car: Car, wheel: Wheel): number {
  const own = car.tyres[wheel]?.kpa;
  if (typeof own === 'number' && own > 0) return own;
  return wheel === 'fl' || wheel === 'fr' ? car.front_kpa : car.rear_kpa;
}

export type Level = 'ok' | 'amber' | 'red' | 'none';

export interface TyreStatus {
  level: Level;
  /** Why, in a few words ("12 % low", "Waiting for a reading"). */
  reason: string;
  /** Percent below recommended (negative = above); null without a reading. */
  belowPct: number | null;
  /** The reading is older than `stale_min`: shown faded, not as a warning
   * (a parked car's sensors go quiet; that's not a fault). */
  stale: boolean;
}

/**
 * Warning level for one tyre, by how far its last reading is below the
 * recommended pressure: at least `red_pct` red, at least `amber_pct` amber.
 * No sensor, or nothing heard from it yet: 'none'. A reading older than
 * `stale_min` keeps its level but is marked stale; going quiet is never a
 * warning by itself (sensors sleep while the car is parked).
 */
export function tyreStatus(
  reading: { kpa: number | null; at: number } | null,
  recommended: number,
  t: TpmsThresholds,
  now: number,
  hasSensor = true,
): TyreStatus {
  if (!hasSensor) return { level: 'none', reason: 'No sensor', belowPct: null, stale: false };
  if (!reading || reading.kpa === null) {
    return { level: 'none', reason: 'Waiting for a reading', belowPct: null, stale: false };
  }
  const stale = (now - reading.at) / 60_000 > t.stale_min;
  const belowPct = ((recommended - reading.kpa) / recommended) * 100;
  // Rounded so what's shown ("10 % low") agrees with the colour.
  const pct = Math.round(belowPct * 10) / 10;
  const low = `${Math.round(pct)} % low`;
  if (pct >= t.red_pct) return { level: 'red', reason: low, belowPct, stale };
  if (pct >= t.amber_pct) return { level: 'amber', reason: low, belowPct, stale };
  return { level: 'ok', reason: 'OK', belowPct, stale };
}

const RANK: Record<Level, number> = { none: 0, ok: 1, amber: 2, red: 3 };

/** The car's overall level: its worst tyre (tyres with no sensor don't count). */
export function worstLevel(levels: Level[]): Level {
  return levels.reduce<Level>((w, l) => (RANK[l] > RANK[w] ? l : w), 'none');
}
