// Cars on the dashboard against the simulator: its car's five TPMS sensors
// (Ford protocol on 433.92 MHz, rear left soft) assigned to a car, shown on
// the top-down overlay with warnings, in each unit. Puts the radio and the
// car list back afterwards.
import { expect, test } from '@playwright/test';

const USER = process.env.SDR_USER ?? 'admin';
const PASS = process.env.SDR_PASS ?? 'devpassword123';
const PSI = 6.894757;

test('a car shows its tyres, warnings and units', async ({ page }, info) => {
  test.skip(info.project.name !== 'desktop-1920', 'state-changing test runs once');
  test.setTimeout(120_000);
  const login = await page.request.post('/api/auth/login', { data: { username: USER, password: PASS } });
  expect(login.ok()).toBeTruthy();
  const radio = await (await page.request.get('/api/radio')).json();
  test.skip(!radio.connected || radio.source !== 'synthetic', `needs the simulated receiver (have ${radio.source})`);
  const me = await (await page.request.get('/api/auth/me')).json();
  const headers = { 'X-CSRF-Token': me.csrf };
  const radioBefore = { center_hz: radio.settings.center_hz, sample_rate: radio.settings.sample_rate };
  const carsBefore = await (await page.request.get('/api/cars')).json();

  try {
    // A sensor can't be on two tyres.
    const twice = await page.request.put('/api/cars', {
      headers,
      data: {
        cars: [
          { name: 'A', front_kpa: 230, rear_kpa: 230, tyres: { fl: { sensor: '5b1d0a01' }, fr: { sensor: '5B1D0A01' } } },
        ],
        thresholds: { amber_pct: 10, red_pct: 20, stale_min: 30 },
      },
    });
    expect(twice.status()).toBe(400);

    const car = {
      name: 'Sim Fiesta',
      kind: 'van',
      colour: '#F2C418',
      reg: 'sd26 sim',
      front_kpa: 32 * PSI,
      rear_kpa: 32 * PSI,
      tyres: {
        fl: { sensor: '5b1d0a01', model: 'Ford' },
        fr: { sensor: '5b1d0a02', model: 'Ford' },
        rl: { sensor: '5b1d0a03', model: 'Ford' },
        rr: { sensor: '5b1d0a04', model: 'Ford' },
        spare: { sensor: '5b1d0a05', model: 'Ford', kpa: 40 * PSI },
      },
    };
    const put = await page.request.put('/api/cars', {
      headers,
      data: { cars: [car], thresholds: { amber_pct: 10, red_pct: 20, stale_min: 30 } },
    });
    expect(put.ok()).toBeTruthy();
    const saved = (await put.json()).cars[0];
    expect(saved.reg).toBe('SD26 SIM');
    expect([saved.kind, saved.colour]).toEqual(['van', '#f2c418']);
    // Only the known vehicle types are accepted.
    const boat = await page.request.put('/api/cars', {
      headers,
      data: { cars: [{ ...car, kind: 'boat' }], thresholds: { amber_pct: 10, red_pct: 20, stale_min: 30 } },
    });
    expect(boat.status()).toBe(422);

    // The ISM block, where the simulated car's sensors send every 20 s.
    expect((await page.request.post('/api/radio', { data: { center_hz: 434_000_000, sample_rate: 1_024_000 }, headers })).ok()).toBeTruthy();

    await page.goto('/');
    await page.evaluate(() => localStorage.setItem('sdr.tpms.unit', 'psi'));
    await page.reload();
    await page.locator('nav').getByRole('button', { name: 'Dashboard', exact: true }).click();
    const card = page.getByTestId('car-card').filter({ hasText: 'Sim Fiesta' });
    await expect(card).toBeVisible();
    await expect(card.locator('.reg')).toHaveText('SD26 SIM');
    await expect(card).toHaveAttribute('data-kind', 'van');
    await expect(card.locator('svg.vehicle')).toHaveAttribute('data-kind', 'van');

    // Every tyre gets a fresh reading within a transmission period or two
    // (readings left from an earlier run are only faded, not missing). A
    // sensor not heard yet has level "none" and doesn't count as stale.
    for (const w of ['fl', 'fr', 'rl', 'rr', 'spare']) {
      await expect(card.locator(`[data-wheel="${w}"]`)).not.toHaveAttribute('data-level', 'none', { timeout: 60_000 });
      await expect(card.locator(`[data-wheel="${w}"]`)).toHaveAttribute('data-stale', 'false', { timeout: 60_000 });
    }
    const rl = card.locator('[data-wheel="rl"]');
    await expect(rl).toHaveAttribute('data-level', 'amber');
    for (const w of ['fl', 'fr', 'rr', 'spare']) {
      await expect(card.locator(`[data-wheel="${w}"]`)).toHaveAttribute('data-level', 'ok');
    }
    // Rear left runs ~27 psi against 32: about 16 % low.
    await expect(rl).toContainText(/2[67]\.\d\s*PSI/);
    await expect(rl).toContainText(/1[4-7] % low/);
    await expect(card.getByTestId('car-summary')).toContainText(/RL 1[4-7] % low/);
    await expect(card).toHaveAttribute('data-level', 'amber');
    await expect(card.locator('[data-wheel="fl"]')).toContainText(/°C/);
    await expect(card.locator('[data-wheel="fl"]')).toContainText(/s ago|min ago/);
    // Each tyre's high and low over the last 24 h.
    await expect(rl.getByTestId('tyre-range')).toContainText(/▲\s*2[67]\.\d\s*▼\s*2[67]\.\d/);

    // The Sensors page says which car and tyre each sensor is on.
    await page.locator('nav').getByRole('button', { name: 'Sensors', exact: true }).click();
    const row = page.locator('tr').filter({ hasText: '5b1d0a03' });
    await expect(row.getByTestId('sensor-car')).toHaveText('Sim Fiesta · SD26 SIM · RL');
    await row.getByRole('button').filter({ hasText: /Ford/ }).first().click();
    await expect(page.getByTestId('sensor-fitted')).toHaveText('Sim Fiesta (SD26 SIM), rear left');
    await page.locator('nav').getByRole('button', { name: 'Dashboard', exact: true }).click();

    // Units: kPa, then bar, and the choice sticks across a reload.
    const units = page.getByRole('group', { name: 'Pressure unit' });
    await units.getByRole('button', { name: 'kPa' }).click();
    await expect(rl).toContainText(/1[89]\d\s*kPa/);
    await units.getByRole('button', { name: 'bar' }).click();
    await expect(rl).toContainText(/1\.\d\d\s*bar/);
    await page.reload();
    await page.locator('nav').getByRole('button', { name: 'Dashboard', exact: true }).click();
    await expect(page.getByTestId('car-card').locator('[data-wheel="rl"]')).toContainText(/bar/);

    // Tighter thresholds turn it red.
    await page.getByRole('button', { name: 'Warnings…' }).click();
    await page.getByLabel(/Amber when at least/).fill('5');
    await page.getByLabel(/Red when at least/).fill('12');
    await page.getByRole('button', { name: 'Save', exact: true }).click();
    await expect(page.getByTestId('car-card').locator('[data-wheel="rl"]')).toHaveAttribute('data-level', 'red');

    // The editor's picker lists the heard sensors with their readings.
    await page.getByTestId('car-card').getByRole('button', { name: 'Edit' }).click();
    const editor = page.getByTestId('car-editor');
    await expect(editor.getByLabel('Type')).toHaveValue('van');
    await expect(editor.getByRole('button', { name: 'Yellow' })).toHaveAttribute('aria-pressed', 'true');
    const pick = editor.getByRole('combobox', { name: 'Front left sensor' });
    await expect(pick).toContainText('5b1d0a01');
    await expect(pick).toContainText(/bar/);
    // Its list can be searched by ID.
    await pick.click();
    await editor.getByLabel('Search front left sensors').fill('0a03');
    // The picker's list, not the vehicle type <select>'s options.
    const opts = editor.getByRole('listbox').getByRole('option');
    await expect(opts).toHaveCount(1);
    await expect(opts.first()).toContainText('5b1d0a03');
    await page.keyboard.press('Escape');
    await expect(editor.getByRole('listbox')).toHaveCount(0);
    await editor.getByRole('button', { name: 'Cancel' }).click();

    // Edit layout: the card's grip makes it two columns wide (kept in this browser).
    await page.getByTestId('edit-layout').click();
    const grip = page.getByRole('button', { name: /^Resize Sim Fiesta/ });
    await grip.focus();
    await page.keyboard.press('ArrowRight');
    await expect(grip).toHaveAccessibleName(/2 of \d columns/);
    const cell = page.locator('.cell').filter({ has: page.getByTestId('car-card') }).first();
    await expect(cell).toHaveAttribute('style', /span 2/);
    await page.keyboard.press('Home');
    await expect(cell).toHaveAttribute('style', /span 1/);
    await page.getByTestId('edit-layout').click();
    await expect(grip).toHaveCount(0);

    // Fits a phone without sideways scrolling.
    await page.setViewportSize({ width: 375, height: 812 });
    await page.waitForTimeout(300);
    const over = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
    expect(over).toBeLessThanOrEqual(0);
  } finally {
    await page.request.post('/api/radio', { data: radioBefore, headers });
    await page.request.put('/api/cars', { data: carsBefore, headers });
  }
});
