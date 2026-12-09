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
  fittedText,
  fittedTo,
  pressurePoints,
  pressureRange,
  rangeStart,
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

test('quiet and missing sensors are not warnings', () => {
  expect(tyreStatus(at(200, 30), 200, t, now)).toMatchObject({ level: 'ok', stale: false }); // just within
  // Older readings are only marked stale; the level still follows the pressure.
  expect(tyreStatus(at(200, 31), 200, t, now)).toMatchObject({ level: 'ok', reason: 'OK', stale: true });
  expect(tyreStatus(at(200, 180), 200, t, now)).toMatchObject({ level: 'ok', stale: true });
  expect(tyreStatus(at(165, 180), 200, t, now)).toMatchObject({ level: 'amber', reason: '18 % low', stale: true });
  expect(tyreStatus(at(150, 600), 200, t, now)).toMatchObject({ level: 'red', stale: true });
  expect(tyreStatus(at(200, 31), 200, { ...t, stale_min: 60 }, now).stale).toBe(false);
  // Never heard: neutral, not red.
  expect(tyreStatus(null, 200, t, now)).toMatchObject({ level: 'none', reason: 'Waiting for a reading' });
  expect(tyreStatus(at(null), 200, t, now).level).toBe('none');
  expect(tyreStatus(null, 200, t, now, false)).toMatchObject({ level: 'none', reason: 'No sensor' });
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

test('which car and tyre a sensor is on', () => {
  const car: Car = {
    id: 1,
    name: 'Toyota',
    reg: 'GU15 RUO',
    front_kpa: 230,
    rear_kpa: 230,
    tyres: { fr: { sensor: '0a1b2c3d', model: 'Toyota' }, spare: { sensor: 'ffee' } },
  };
  const dev = (dev_id: string | null, model: string) => ({ dev_id, model }) as never;
  const fr = fittedTo(dev('0A1B2C3D', 'Toyota'), [car]);
  expect(fr?.wheel.id).toBe('fr');
  expect(fittedText(fr!)).toBe('Toyota (GU15 RUO), front right');
  expect(fittedTo(dev('0a1b2c3d', 'Ford'), [car])).toBeNull(); // same ID, other make
  expect(fittedText(fittedTo(dev('ffee', 'Schrader'), [{ ...car, reg: '' }])!)).toBe('Toyota, spare');
  expect(fittedTo(dev(null, 'Toyota'), [car])).toBeNull();
});

test('high and low pressure over a window', () => {
  const pts = pressurePoints([
    { ts: 5000, data: { pressure_kPa: 220 } },
    { ts: 4000, data: { pressure_PSI: 30 } }, // 206.8 kPa
    { ts: 3000, data: { temperature_C: 9 } }, // no pressure: skipped
    { ts: 2000, data: { pressure_kPa: 231 } },
    { ts: 1000, data: { pressure_kPa: 190 } },
  ]);
  expect(pts.map((p) => p.t)).toEqual([5000, 4000, 2000, 1000]);
  const r = pressureRange(pts, 1500)!;
  expect(r.hi).toEqual({ t: 2000, kpa: 231 });
  expect(r.lo.t).toBe(4000);
  expect(r.lo.kpa).toBeCloseTo(206.84, 2);
  expect(pressureRange(pts, 0)!.lo.kpa).toBe(190); // the older low counts with a longer window
  expect(pressureRange(pts, 6000)).toBeNull();
  expect(pressureRange([], 0)).toBeNull();
});

test('a high/low reset starts the range later', () => {
  expect(rangeStart(1000, null)).toBe(1000);
  expect(rangeStart(1000, 500)).toBe(1000); // a reset before the window changes nothing
  expect(rangeStart(1000, 4000)).toBe(4000);
});
