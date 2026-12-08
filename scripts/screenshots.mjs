// Takes the README screenshots from a running sdrd (normally the dev stack with
// the simulated receiver). Run it through ./scripts/screenshots.sh.
import { chromium } from 'playwright';

const URL = process.env.SDR_URL ?? 'http://localhost:8080';
const USER = process.env.SDR_USER ?? 'admin';
const PASS = process.env.SDR_PASS ?? 'devpassword123';
const OUT = process.env.OUT_DIR ?? '/out';
// ONLY=cars takes just the dashboard's car shot.
const ONLY = process.env.ONLY ?? '';

const browser = await chromium.launch();
const ctx = await browser.newContext({
  baseURL: URL,
  viewport: { width: 1440, height: 900 },
  colorScheme: 'dark',
});
const page = await ctx.newPage();
const shot = (name, opts = {}) => page.screenshot({ path: `${OUT}/${name}.png`, ...opts });
const tab = async (name, wait = 2500) => {
  await page.locator('nav').getByRole('button', { name, exact: true }).click();
  await page.waitForTimeout(wait);
};

const r = await page.request.post('/api/auth/login', { data: { username: USER, password: PASS } });
if (!r.ok()) throw new Error(`login failed: ${r.status()}`);
await page.goto('/');
await page.locator('nav').waitFor();

/** The dashboard's car view: the simulator's car, its sensors heard on the
 * ISM block (every 20 s). Puts the radio and car list back afterwards. */
async function carsShot() {
  const headers = { 'X-CSRF-Token': (await (await page.request.get('/api/auth/me')).json()).csrf };
  const radio = (await (await page.request.get('/api/radio')).json()).settings;
  const before = await (await page.request.get('/api/cars')).json();
  const psi = (v) => v * 6.894757;
  const s = (id) => ({ sensor: id, model: 'Ford' });
  await page.request.put('/api/cars', {
    headers,
    data: {
      ...before,
      cars: [
        {
          name: 'Family car',
          reg: 'SD26 SIM',
          front_kpa: psi(32),
          rear_kpa: psi(32),
          tyres: { fl: s('5b1d0a01'), fr: s('5b1d0a02'), rl: s('5b1d0a03'), rr: s('5b1d0a04'), spare: { ...s('5b1d0a05'), kpa: psi(40) } },
        },
      ],
    },
  });
  await page.request.post('/api/radio', { data: { center_hz: 434_000_000, sample_rate: 1_024_000 }, headers });
  await page.evaluate(() => localStorage.setItem('sdr.tpms.unit', 'psi'));
  await page.reload();
  await page.locator('nav').waitFor();
  await page.getByRole('group', { name: 'Receiver size' }).getByRole('button', { name: 'Compact' }).click();
  await tab('Dashboard', 500);
  // Wait until every tyre has a reading.
  await page.waitForFunction(
    () => document.querySelectorAll('[data-testid="car-card"] .tyre .num').length >= 5 &&
      ![...document.querySelectorAll('[data-testid="car-card"] .tyre .num')].some((e) => e.textContent === '—'),
    null,
    { timeout: 90_000 },
  );
  await page.locator('[data-testid="car-card"]').first().screenshot({ path: `${OUT}/cars.png` });
  await page.request.put('/api/cars', { headers, data: before });
  await page.request.post('/api/radio', { data: { center_hz: radio.center_hz, sample_rate: radio.sample_rate }, headers });
}

if (ONLY === 'cars') {
  await carsShot();
  await browser.close();
  process.exit(0);
}

const receiver = page.locator('section[aria-label="Receiver"]');
const adsb = async () => (await (await page.request.get('/api/adsb')).json()).status;

// Receiver + spectrum, listening, so the meters and channel marker show. Taller
// window so the waterfall fits under the full-size front panel.
await page.setViewportSize({ width: 1440, height: 1250 });
await tab('Spectrum');
await receiver.getByRole('button', { name: 'Play' }).first().click();
await page.waitForTimeout(6000);
await shot('spectrum');

await page.setViewportSize({ width: 1440, height: 900 });
await receiver.getByRole('button', { name: 'Bookmarks' }).first().click();
await page.waitForTimeout(800);
await page.getByRole('button', { name: 'Calling', exact: true }).click();
await page.waitForTimeout(800);
await shot('bookmarks');
await page.keyboard.press('Escape');
await receiver.getByRole('button', { name: 'Stop' }).first().click();

// The other pages with the front panel folded to one line.
await page.getByRole('group', { name: 'Receiver size' }).getByRole('button', { name: 'Compact' }).click();

// Aircraft need an ADS-B receiver: borrow a simulated one, then put back
// whatever was chosen before.
const adsbBefore = (await adsb()).receiver?.device_id ?? 'off';
await tab('Settings');
await page.locator('#adsb-dev').selectOption('sim-v4');
for (let i = 0; i < 30 && (await adsb()).aircraft < 6; i++) await page.waitForTimeout(1000);
await tab('Aircraft', 6000);
await shot('aircraft');
await tab('Settings');
await page.locator('#adsb-dev').selectOption(adsbBefore);

for (const [name, file] of [
  ['Sensors', 'sensors'],
  ['APRS', 'aprs'],
  ['Satellites', 'passes'],
  ['Settings', 'settings'],
]) {
  await tab(name, name === 'APRS' ? 5000 : 2500);
  await shot(file);
  if (name === 'Satellites') {
    // The satellite map, flat and as a globe.
    const map = page.locator('.satmap');
    await map.scrollIntoViewIfNeeded();
    await page.waitForTimeout(1500);
    await map.screenshot({ path: `${OUT}/satmap.png` });
    await map.getByRole('button', { name: '3D globe' }).click();
    await page.waitForTimeout(5000);
    await map.screenshot({ path: `${OUT}/globe.png` });
    await map.getByRole('button', { name: '2D map' }).click();
    // SSTV pictures are the second part of the Satellites page.
    await page.getByRole('group', { name: 'Satellites' }).getByRole('button', { name: 'SSTV pictures' }).click();
    await page.waitForTimeout(2500);
    await shot('sstv');
  }
}

await carsShot();

// The phone layout.
await page.setViewportSize({ width: 390, height: 844 });
await tab('Spectrum', 3000);
await shot('phone');

await browser.close();
