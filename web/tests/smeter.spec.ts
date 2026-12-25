// The S-meter's dBm estimate (pure functions, no server needed).
import { expect, test } from '@playwright/test';
import type { RadioState } from '../src/lib/api';
import { directSampling } from '../src/lib/coverage';
import { toDbm } from '../src/lib/smeter';

test('tuner gain counts only while the tuner is in use', () => {
  expect(toDbm(-50, 20, false, 0)).toBe(-80);
  expect(toDbm(-50, null, false, 0)).toBe(-90); // AGC: about 30 dB
  // HF by direct sampling bypasses the tuner, whatever its gain is set to.
  expect(toDbm(-50, 20, true, 0)).toBe(-60);
  expect(toDbm(-50, null, true, 3)).toBe(-57);
});

test('direct sampling: by itself below 24 MHz, or set by hand', () => {
  const radio = (hf_auto: boolean, center_hz: number, direct_sampling = 0) =>
    ({ hf_auto, settings: { center_hz, direct_sampling } }) as RadioState;
  expect(directSampling(radio(true, 7_100_000))).toBe(true);
  expect(directSampling(radio(true, 24_000_000))).toBe(false);
  expect(directSampling(radio(false, 7_100_000))).toBe(false); // e.g. a V4's upconverter
  expect(directSampling(radio(false, 7_100_000, 2))).toBe(true);
  expect(directSampling(null)).toBe(false);
});
