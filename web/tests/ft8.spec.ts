// FT8: the distance maths, and stations decoded from a simulated receiver of its own.
import { expect, test } from '@playwright/test';
import { arc, compass, kmText, path } from '../src/lib/ft8';

const USER = process.env.SDR_USER ?? 'admin';
const PASS = process.env.SDR_PASS ?? 'devpassword123';

test('distances and bearings', () => {
  // London to New York: about 5,570 km, setting off at 288°.
  const p = path(51.5, -0.12, 40.7, -74);
  expect(p.km).toBeGreaterThan(5540);
  expect(p.km).toBeLessThan(5600);
  expect(Math.round(p.bearing)).toBe(288);
  expect(compass(p.bearing)).toBe('W');
  expect(compass(350)).toBe('N');
  expect(path(10, 20, 10, 20).km).toBe(0);
  expect(kmText(40)).toBe('under 100 km');
  // Japan to California crosses the antimeridian: two pieces, no line across the map.
  const segs = arc(35.5, 139, 37.5, -122);
  expect(segs.length).toBe(2);
  for (const s of segs) for (let i = 1; i < s.length; i++) expect(Math.abs(s[i][1] - s[i - 1][1])).toBeLessThan(30);
  expect(arc(1, 2, 1, 2)).toEqual([]);
});

test('FT8 stations are decoded, listed and mapped', async ({ page }, info) => {
  test.skip(info.project.name !== 'desktop-1920', 'state-changing test runs once');
  test.setTimeout(120_000);
  expect((await page.request.post('/api/auth/login', { data: { username: USER, password: PASS } })).ok()).toBeTruthy();
  const radio = await (await page.request.get('/api/radio')).json();
  test.skip(radio.source !== 'synthetic', 'needs the simulated receiver');
  const me = await (await page.request.get('/api/auth/me')).json();
  const headers = { 'X-CSRF-Token': me.csrf };
  const receiver = (id: string) => page.request.post('/api/receivers/ft8/device', { headers, data: { id } });
  try {
    expect((await receiver('sim-nesdr5')).ok()).toBeTruthy();
    await page.goto('/#ft8');
    await expect(page.getByText('Own receiver')).toBeVisible({ timeout: 15_000 });
    await expect(page.locator('.ft8 .status')).toContainText('20 m 14.074 MHz', { timeout: 15_000 });
    // One whole slot of each half of the stations: 45 s at most.
    const stations = page.locator('.ft8 .stations');
    for (const call of ['G4SIM', 'JA1SIM', 'VK3SIM', 'SM5SIM']) {
      await expect(stations.getByText(call, { exact: true })).toBeVisible({ timeout: 60_000 });
    }
    // SM5SIM only sends a report, so there's nowhere to put it on the map.
    await expect(stations.getByRole('button', { name: /SM5SIM/ })).toContainText('no locator');
    await expect(page.locator('.ft8-dot')).not.toHaveCount(0);
    await stations.getByRole('button', { name: /VK3SIM/ }).click();
    await expect(page.locator('.ft8 .side').getByText('CQ VK3SIM QF22').first()).toBeVisible();
    const devices = await (await page.request.get('/api/devices?decoder=ft8')).json();
    const vk = devices.find((d: any) => d.dev_id === 'VK3SIM');
    expect([vk.lat, vk.lon, vk.last_data.band]).toEqual([-37.5, 145, '20 m']);
  } finally {
    await receiver('off');
  }
});
