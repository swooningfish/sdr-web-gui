// Tyre pressure units and warning levels (web/src/lib/tpms.ts). Plain
// functions, so no browser or server is needed; run once, not per screen size.
import { expect, test } from '@playwright/test';
import type { Car } from '../src/lib/api';
import {
  DEFAULT_THRESHOLDS,
  formatPressure,
  fromKpa,
  matchDevice,
  readingKpa,
  readingTempC,
  recommendedKpa,
  toKpa,
  tyreStatus,
  worstLevel,
} from '../src/lib/tpms';

test.beforeEach(({}, info) => {
  test.skip(info.project.name !== 'desktop-1920', 'unit tests run once');
});

test('pressure unit conversion', () => {
  expect(toKpa(1, 'psi')).toBeCloseTo(6.894757, 6);
  expect(toKpa(2.2, 'bar')).toBeCloseTo(220, 9);
  expect(toKpa(230, 'kpa')).toBe(230);
  expect(fromKpa(220, 'psi')).toBeCloseTo(31.908, 3);
  expect(fromKpa(220, 'bar')).toBeCloseTo(2.2, 9);
  // Round trips in every unit.
  for (const u of ['psi', 'kpa', 'bar'] as const) {
    expect(fromKpa(toKpa(33.3, u), u)).toBeCloseTo(33.3, 9);
  }
  // Display precision per unit.
  expect(formatPressure(220, 'psi')).toBe('31.9');
  expect(formatPressure(220, 'kpa')).toBe('220');
  expect(formatPressure(224.4, 'bar')).toBe('2.24');
  expect(formatPressure(toKpa(32, 'psi'), 'psi')).toBe('32.0');
});

test('readings from rtl_433 in any unit', () => {
  expect(readingKpa({ pressure_kPa: 225 })).toBe(225);
  expect(readingKpa({ pressure_PSI: 30 })).toBeCloseTo(206.84, 2);
  expect(readingKpa({ pressure_bar: 2.5 })).toBeCloseTo(250, 9);
  // A barometer's hPa is not a tyre pressure.
  expect(readingKpa({ pressure_hPa: 1013 })).toBeNull();
  expect(readingTempC({ temperature_C: 12 })).toBe(12);
  expect(readingTempC({ temperature_F: 50 })).toBeCloseTo(10, 9);
  expect(readingTempC({})).toBeNull();
});

const now = 1_800_000_000_000;
const t = DEFAULT_THRESHOLDS;
const at = (kpa: number | null, minsAgo = 1) => ({ kpa, at: now - minsAgo * 60_000 });

test('warning thresholds', () => {
  expect(t).toEqual({ amber_pct: 10, red_pct: 20, stale_min: 30 });
  // 200 kPa recommended.
  expect(tyreStatus(at(200), 200, t, now).level).toBe('ok');
  expect(tyreStatus(at(240), 200, t, now).level).toBe('ok'); // over is not flagged
  expect(tyreStatus(at(181), 200, t, now).level).toBe('ok'); // 9.5 % low
  expect(tyreStatus(at(180), 200, t, now).level).toBe('amber'); // exactly 10 %
  expect(tyreStatus(at(165), 200, t, now)).toMatchObject({ level: 'amber', reason: '18 % low' });
  expect(tyreStatus(at(160), 200, t, now).level).toBe('red'); // exactly 20 %
  expect(tyreStatus(at(100), 200, t, now)).toMatchObject({ level: 'red', reason: '50 % low', belowPct: 50 });
  // Configurable.
  const strict = { amber_pct: 5, red_pct: 8, stale_min: 10 };
  expect(tyreStatus(at(189), 200, strict, now).level).toBe('amber');
  expect(tyreStatus(at(183), 200, strict, now).level).toBe('red');
  // Rounding doesn't show "10 % low" in green: 9.99 % counts as 10 %.
  expect(tyreStatus(at(180.02), 200, t, now).level).toBe('amber');
});

test('stale and missing sensors', () => {
  expect(tyreStatus(at(200, 30), 200, t, now).level).toBe('ok'); // just within
  expect(tyreStatus(at(200, 31), 200, t, now)).toMatchObject({ level: 'red', reason: 'No reading for 31 min' });
  expect(tyreStatus(at(200, 180), 200, t, now).reason).toBe('No reading for 3 h');
  expect(tyreStatus(at(200, 31), 200, { ...t, stale_min: 60 }, now).level).toBe('ok');
  expect(tyreStatus(null, 200, t, now)).toMatchObject({ level: 'red', reason: 'No reading yet' });
  expect(tyreStatus(at(null), 200, t, now).level).toBe('red');
  expect(tyreStatus(null, 200, t, now, false).level).toBe('none');
  expect(worstLevel(['none', 'ok', 'amber', 'ok'])).toBe('amber');
  expect(worstLevel(['ok', 'red', 'amber'])).toBe('red');
  expect(worstLevel(['none', 'none'])).toBe('none');
});

test('recommended pressures and sensor matching', () => {
  const car: Car = {
    id: 1,
    name: 'Fiesta',
    reg: '',
    front_kpa: 230,
    rear_kpa: 210,
    tyres: { rr: { sensor: '5B1D0A04', kpa: 250 }, spare: { sensor: 'abc' } },
  };
  expect(recommendedKpa(car, 'fl')).toBe(230);
  expect(recommendedKpa(car, 'rl')).toBe(210);
  expect(recommendedKpa(car, 'rr')).toBe(250);
  expect(recommendedKpa(car, 'spare')).toBe(210);

  const dev = (id: number, dev_id: string, model: string, last_seen: number) =>
    ({ id, dev_id, model, last_seen, kind: 'TPMS', last_data: {} }) as never;
  const devices = [dev(1, '5b1d0a04', 'Ford', 10), dev(2, '5b1d0a04', 'Toyota', 20), dev(3, 'zzz', 'Ford', 30)];
  expect(matchDevice(car.tyres.rr, devices)?.id).toBe(2); // case-insensitive, latest heard
  expect(matchDevice({ sensor: '5b1d0a04', model: 'Ford' }, devices)?.id).toBe(1);
  expect(matchDevice(car.tyres.spare, devices)).toBeNull();
  expect(matchDevice(undefined, devices)).toBeNull();
});
