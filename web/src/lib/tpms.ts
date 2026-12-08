// Tyre pressures for the dashboard's car view: units, readings from rtl_433
// TPMS sensors, and the warning levels. Pressures are kept in kPa everywhere
// and only converted for display and entry.
import type { Car, Device, Json, TpmsThresholds, Tyre, Wheel } from './api';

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
  /** Why, in a few words ("12 % low", "No reading for 45 min"). */
  reason: string;
  /** Percent below recommended (negative = above); null without a reading. */
  belowPct: number | null;
}

/**
 * Warning level for one tyre. No sensor: 'none'. No reading ever, or none
 * within `stale_min`: red. Otherwise by how far below the recommended
 * pressure it is: at least `red_pct` red, at least `amber_pct` amber.
 */
export function tyreStatus(
  reading: { kpa: number | null; at: number } | null,
  recommended: number,
  t: TpmsThresholds,
  now: number,
  hasSensor = true,
): TyreStatus {
  if (!hasSensor) return { level: 'none', reason: 'No sensor', belowPct: null };
  if (!reading || reading.kpa === null) return { level: 'red', reason: 'No reading yet', belowPct: null };
  const quietMin = (now - reading.at) / 60_000;
  const belowPct = ((recommended - reading.kpa) / recommended) * 100;
  if (quietMin > t.stale_min) {
    return { level: 'red', reason: `No reading for ${quietFor(quietMin)}`, belowPct };
  }
  // Rounded so what's shown ("10 % low") agrees with the colour.
  const pct = Math.round(belowPct * 10) / 10;
  const low = `${Math.round(pct)} % low`;
  if (pct >= t.red_pct) return { level: 'red', reason: low, belowPct };
  if (pct >= t.amber_pct) return { level: 'amber', reason: low, belowPct };
  return { level: 'ok', reason: 'OK', belowPct };
}

function quietFor(min: number): string {
  if (min < 120) return `${Math.round(min)} min`;
  if (min < 48 * 60) return `${Math.round(min / 60)} h`;
  return `${Math.round(min / 1440)} days`;
}

const RANK: Record<Level, number> = { none: 0, ok: 1, amber: 2, red: 3 };

/** The car's overall level: its worst tyre (tyres with no sensor don't count). */
export function worstLevel(levels: Level[]): Level {
  return levels.reduce<Level>((w, l) => (RANK[l] > RANK[w] ? l : w), 'none');
}
