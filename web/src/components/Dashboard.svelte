<script lang="ts">
  import { untrack } from 'svelte';
  import { api, ApiError, type Car, type CarsConfig, type Device, type EventRow, type TpmsThresholds } from '../lib/api';
  import {
    DEFAULT_THRESHOLDS,
    UNITS,
    isTpms,
    loadUnit,
    matchDevice,
    pressurePoints,
    readingKpa,
    saveUnit,
    type PressurePoint,
    type PressureUnit,
  } from '../lib/tpms';
  import CarCard from './CarCard.svelte';
  import CarEditor from './CarEditor.svelte';
  import { CHART_FIELDS, deviceTitle, readings, series } from '../lib/sensors';
  import { relTime } from '../lib/format';
  import { confirmAsk } from '../lib/confirm.svelte';
  import DeviceIdent from './DeviceIdent.svelte';
  import Sparkline from './Sparkline.svelte';
  import ResizeHandle from './ResizeHandle.svelte';
  import { cardStyle, gridCols } from '../lib/dashlayout.svelte';

  let {
    isAdmin,
    active,
    onopen,
  }: { isAdmin: boolean; active: boolean; onopen: (id: number) => void } = $props();

  const DAY = 24 * 3600_000;
  /** Headline values per card; signal strength goes in the footer instead. */
  const HEADLINE = CHART_FIELDS.filter((f) => f.key !== 'rssi');

  let devices = $state<Device[]>([]);
  let history = $state<Record<number, EventRow[]>>({});
  let loaded = $state(false);
  let denied = $state(false);
  let err = $state<string | null>(null);
  /** Layout editing: resize cards (any viewer, kept in this browser), and for
   * admins move, reset or remove sensors. */
  let editing = $state(false);
  const GAP = 16;
  let vehiclesW = $state(0);
  let sensorsW = $state(0);
  const vehicleCols = $derived(gridCols(vehiclesW, 380, GAP));
  const sensorCols = $derived(gridCols(sensorsW, 340, GAP));
  let busy = $state(false);
  let now = $state(Date.now());

  // Vehicles (cars in the API) with a TPMS sensor per tyre.
  let cars = $state<CarsConfig | null>(null);
  let tpms = $state<Device[]>([]);
  let unit = $state<PressureUnit>(loadUnit());
  /** The car in the editor (id 0 = a new one). */
  let editingCar = $state<Car | null>(null);
  let showThresholds = $state(false);
  let draftT = $state<TpmsThresholds>({ ...DEFAULT_THRESHOLDS });
  let carErr = $state<string | null>(null);
  let carBusy = $state(false);
  /** Last 24 h of pressures for each sensor fitted to a car, newest first. */
  let tyreHistory = $state<Record<number, PressurePoint[]>>({});

  async function loadCars() {
    try {
      const [cfg, devs] = await Promise.all([api.cars(), api.devices('rtl_433')]);
      cars = cfg;
      tpms = devs.filter(isTpms).sort((a, b) => b.last_seen - a.last_seen);
      await loadTyreHistory();
    } catch (e) {
      // Without sensor access there's nothing to show; the sensor cards say so.
      if (!(e instanceof ApiError && e.status === 403)) carErr = e instanceof Error ? e.message : String(e);
    }
  }

  /** Fetch the day's readings for the fitted sensors (for each tyre's high and low). */
  async function loadTyreHistory() {
    if (!cars) return;
    const since = Date.now() - DAY;
    const ids = new Set<number>();
    for (const c of cars.cars) {
      for (const t of Object.values(c.tyres)) {
        const d = matchDevice(t, tpms);
        if (d) ids.add(d.id);
      }
    }
    const list = [...ids];
    const evs = await Promise.all(list.map((id) => api.deviceEvents(id, { since, limit: 5000 }).catch(() => [])));
    tyreHistory = Object.fromEntries(list.map((id, i) => [id, pressurePoints(evs[i])]));
  }

  function setUnit(u: PressureUnit) {
    unit = u;
    saveUnit(u);
  }

  async function storeCars(next: CarsConfig): Promise<boolean> {
    carBusy = true;
    carErr = null;
    try {
      cars = await api.setCars(next);
      return true;
    } catch (e) {
      carErr = e instanceof Error ? e.message : String(e);
      return false;
    } finally {
      carBusy = false;
    }
  }

  async function saveCar(c: Car) {
    if (!cars) return;
    const mine = new Set(Object.values(c.tyres).map((t) => t?.sensor).filter(Boolean));
    // A sensor belongs to one tyre: picking it here takes it off any other car.
    const strip = (x: Car): Car => ({
      ...x,
      tyres: Object.fromEntries(
        Object.entries(x.tyres).map(([w, t]) => [w, t?.sensor && mine.has(t.sensor) ? { ...t, sensor: null, model: null } : t]),
      ),
    });
    const list = c.id
      ? cars.cars.map((x) => (x.id === c.id ? c : strip(x)))
      : [...cars.cars.map(strip), c];
    if (await storeCars({ ...cars, cars: list })) {
      editingCar = null;
      loadTyreHistory();
    }
  }

  async function deleteCar(c: Car) {
    if (!cars) return;
    const ok = await confirmAsk(`Delete ${c.name}? Its sensor assignments go with it.`, {
      ok: 'Delete vehicle',
      danger: true,
    });
    if (!ok) return;
    if (await storeCars({ ...cars, cars: cars.cars.filter((x) => x.id !== c.id) })) editingCar = null;
  }

  async function saveThresholds(e: SubmitEvent) {
    e.preventDefault();
    if (!cars) return;
    if (await storeCars({ ...cars, thresholds: { ...draftT } })) showThresholds = false;
  }

  function newCar(): Car {
    return { id: 0, name: '', kind: 'car', colour: null, reg: '', front_kpa: 0, rear_kpa: 0, tyres: {} };
  }

  function fail(e: unknown) {
    if (e instanceof ApiError && e.status === 403) denied = true;
    else err = e instanceof Error ? e.message : String(e);
  }

  async function load() {
    err = null;
    try {
      const ds = await api.dashboard();
      const since = Date.now() - DAY;
      const hs = await Promise.all(ds.map((d) => api.deviceEvents(d.id, { since, limit: 5000 })));
      now = Date.now();
      devices = ds;
      history = Object.fromEntries(ds.map((d, i) => [d.id, hs[i]]));
    } catch (e) {
      fail(e);
    } finally {
      loaded = true;
    }
  }

  // Reload whenever the tab is opened: pins may have changed on the Sensors tab.
  $effect(() => {
    if (active)
      untrack(() => {
        load();
        loadCars();
      });
  });

  $effect(() => {
    const t = setInterval(() => (now = Date.now()), 5000);
    return () => clearInterval(t);
  });

  /** Called by App for every live sensor event. */
  export function push(device: Device, event: EventRow) {
    if (device.decoder === 'rtl_433' && isTpms(device)) {
      const j = tpms.findIndex((d) => d.id === device.id);
      if (j >= 0) tpms.splice(j, 1);
      tpms.unshift(device);
      now = Date.now();
      const kpa = readingKpa(event.data);
      const h = tyreHistory[device.id];
      if (h && kpa !== null) {
        const cutoff = now - DAY;
        tyreHistory[device.id] = [{ t: event.ts, kpa }, ...h.filter((p) => p.t >= cutoff && p.t !== event.ts)];
      }
    }
    const i = devices.findIndex((d) => d.id === device.id);
    if (i < 0) return;
    devices[i] = device;
    now = Date.now();
    const cutoff = now - DAY;
    // An event sent again (a burst saved with it) replaces itself.
    const prev = (history[device.id] ?? []).filter((e) => e.ts >= cutoff && e.id !== event.id);
    history[device.id] = [event, ...prev].sort((a, b) => b.ts - a.ts);
  }

  /** Quiet for much longer than its usual reporting interval. */
  function isStale(d: Device, h: EventRow[]): boolean {
    const quiet = now - d.last_seen;
    if (h.length < 3) return quiet > 3600_000;
    const gaps = h.slice(1).map((e, i) => h[i].ts - e.ts).sort((a, b) => a - b);
    return quiet > Math.max(10 * 60_000, 3 * gaps[Math.floor(gaps.length / 2)]);
  }

  function metrics(d: Device, h: EventRow[]) {
    return HEADLINE.filter((f) => typeof d.last_data[f.key] === 'number')
      .slice(0, 3)
      .map((f) => {
        const points = series(h, f.key);
        const since = d.range_from ?? 0;
        return {
          ...f,
          value: d.last_data[f.key] as number,
          points,
          range: extremes(since ? points.filter((p) => p.t >= since) : points),
        };
      });
  }

  /** Lowest and highest reading in the window, with when each happened. */
  function extremes(points: { t: number; v: number }[]) {
    if (points.length < 2) return null;
    let lo = points[0];
    let hi = points[0];
    for (const p of points) {
      if (p.v < lo.v) lo = p;
      if (p.v > hi.v) hi = p;
    }
    return { lo, hi };
  }

  function at(t: number): string {
    return new Date(t).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
  }

  /** Chart start: the oldest reading, so a new sensor isn't squashed into the
   * right-hand edge of a 24 h axis; at least 1 h, at most 24 h. */
  function chartFrom(h: EventRow[]): number {
    const oldest = h.at(-1)?.ts ?? now;
    return Math.min(now - 3600_000, Math.max(now - DAY, oldest));
  }

  /** What the high and low cover: since a reset inside the chart, else the chart. */
  function rangeLabel(d: Device, from: number): string {
    return d.range_from && d.range_from > from ? `since reset at ${at(d.range_from)}` : `in the last ${spanLabel(from)}`;
  }

  function replaceDevice(d: Device) {
    const i = devices.findIndex((x) => x.id === d.id);
    if (i >= 0) devices[i] = d;
    const j = tpms.findIndex((x) => x.id === d.id);
    if (j >= 0) tpms[j] = d;
  }

  /** Start a sensor's high and low afresh from now. */
  async function resetRange(d: Device) {
    busy = true;
    try {
      replaceDevice(await api.updateDevice(d.id, { reset_range: true }));
    } catch (e) {
      fail(e);
    } finally {
      busy = false;
    }
  }

  /** Delete a sensor's stored readings; it stays on the dashboard. */
  async function clearHistory(d: Device) {
    const ok = await confirmAsk(
      `Clear the history of ${deviceTitle(d)}? Its ${d.count} stored readings are deleted; the sensor stays. This cannot be undone.`,
      { ok: 'Clear history', danger: true },
    );
    if (!ok) return;
    busy = true;
    try {
      replaceDevice(await api.clearHistory(d.id));
      history[d.id] = [];
      if (tyreHistory[d.id]) tyreHistory[d.id] = [];
    } catch (e) {
      fail(e);
    } finally {
      busy = false;
    }
  }

  /** Reset the high and low of every sensor fitted to a vehicle. */
  async function resetCarRange(c: Car) {
    const ids = new Set<number>();
    for (const t of Object.values(c.tyres)) {
      const d = matchDevice(t, tpms);
      if (d) ids.add(d.id);
    }
    carBusy = true;
    carErr = null;
    try {
      const updated = await Promise.all([...ids].map((id) => api.updateDevice(id, { reset_range: true })));
      updated.forEach(replaceDevice);
    } catch (e) {
      carErr = e instanceof Error ? e.message : String(e);
    } finally {
      carBusy = false;
    }
  }

  function spanLabel(from: number): string {
    const hrs = Math.round((now - from) / 3600_000);
    return hrs >= 24 ? '24 h' : `${hrs} h`;
  }

  async function move(i: number, by: number) {
    const j = i + by;
    if (j < 0 || j >= devices.length) return;
    const order = devices.map((d) => d.id);
    [order[i], order[j]] = [order[j], order[i]];
    busy = true;
    try {
      devices = await api.setDashboardOrder(order);
    } catch (e) {
      fail(e);
    } finally {
      busy = false;
    }
  }

  async function unpin(d: Device) {
    busy = true;
    try {
      await api.updateDevice(d.id, { dashboard: false });
      devices = devices.filter((x) => x.id !== d.id);
    } catch (e) {
      fail(e);
    } finally {
      busy = false;
    }
  }
</script>

{#if denied}
  <section class="panel">
    <h2>Dashboard</h2>
    <p class="muted">Sensor data is only shown to admins on this server.</p>
  </section>
{:else}
  <div class="head">
    <h2>Dashboard</h2>
    {#if devices.length > 0 || (cars?.cars.length ?? 0) > 0}
      <button
        type="button"
        class="small"
        class:active={editing}
        aria-pressed={editing}
        data-testid="edit-layout"
        onclick={() => (editing = !editing)}>{editing ? 'Done' : 'Edit layout'}</button
      >
    {/if}
  </div>
  {#if err}<p class="error">{err}</p>{/if}
  {#if editing}
    <p class="edit-hint small-text" role="status">
      Drag a card's corner grip to make it wider or taller (double-click the grip to reset). Sizes are kept in this
      browser{isAdmin ? '; the buttons on each sensor move or remove it for everyone' : ''}.
    </p>
  {/if}

  {#if cars && (cars.cars.length > 0 || isAdmin)}
    <section class="cars" aria-labelledby="cars-h">
      <div class="head sub">
        <h3 id="cars-h">Vehicles</h3>
        <div class="tools">
          <div class="seg" role="group" aria-label="Pressure unit">
            {#each UNITS as u (u.id)}
              <button type="button" class="small" class:active={unit === u.id} aria-pressed={unit === u.id}
                onclick={() => setUnit(u.id)}>{u.label}</button
              >
            {/each}
          </div>
          {#if isAdmin}
            <button
              type="button"
              class="small"
              class:active={showThresholds}
              onclick={() => {
                draftT = { ...(cars?.thresholds ?? DEFAULT_THRESHOLDS) };
                showThresholds = !showThresholds;
              }}>Warnings…</button
            >
            <button type="button" class="small" disabled={!!editingCar} onclick={() => (editingCar = newCar())}
              >Add vehicle</button
            >
          {/if}
        </div>
      </div>
      {#if carErr}<p class="error">{carErr}</p>{/if}

      {#if showThresholds && isAdmin}
        <form class="panel thresholds" onsubmit={saveThresholds}>
          <label
            ><span class="swatch amber"></span>Amber when at least
            <input type="number" bind:value={draftT.amber_pct} min="1" max="89" step="1" required />% below recommended</label
          >
          <label
            ><span class="swatch red"></span>Red when at least
            <input type="number" bind:value={draftT.red_pct} min="2" max="90" step="1" required />% below</label
          >
          <label
            >Fade readings older than
            <input type="number" bind:value={draftT.stale_min} min="1" max="10080" step="1" required />minutes</label
          >
          <div class="actions">
            <button type="submit" class="small primary" disabled={carBusy}>Save</button>
            <button type="button" class="small" onclick={() => (showThresholds = false)}>Cancel</button>
          </div>
        </form>
      {/if}

      {#if editingCar && editingCar.id === 0}
        <CarEditor
          car={editingCar}
          others={cars.cars}
          devices={tpms}
          {unit}
          {now}
          busy={carBusy}
          onsave={saveCar}
          oncancel={() => (editingCar = null)}
          ondelete={null}
        />
      {/if}

      {#if cars.cars.length === 0 && !editingCar}
        <section class="panel">
          <p class="muted">
            Add a car, van or other vehicle to see each tyre's pressure from its TPMS sensor, with a warning when one
            is low or goes quiet.
          </p>
        </section>
      {/if}

      {#if cars.cars.length > 0}
        <div class="grid cars-grid" bind:clientWidth={vehiclesW}>
          {#each cars.cars as c (c.id)}
            {#if editingCar && editingCar.id === c.id}
              <CarEditor
                car={c}
                others={cars.cars.filter((x) => x.id !== c.id)}
                devices={tpms}
                {unit}
                {now}
                busy={carBusy}
                onsave={saveCar}
                oncancel={() => (editingCar = null)}
                ondelete={() => deleteCar(c)}
              />
            {:else}
              <div class="cell" class:editing style={cardStyle(`v:${c.id}`, vehicleCols)}>
              <CarCard
                car={c}
                devices={tpms}
                thresholds={cars.thresholds}
                {unit}
                {now}
                {isAdmin}
                history={tyreHistory}
                busy={carBusy}
                onedit={() => (editingCar = c)}
                onresetrange={() => resetCarRange(c)}
                {onopen}
              />
              {#if editing}<ResizeHandle key="v:{c.id}" cols={vehicleCols} label={c.name} />{/if}
              </div>
            {/if}
          {/each}
        </div>
      {/if}
    </section>
    <h3 class="sensors-h">Sensors</h3>
  {/if}

  {#if loaded && devices.length === 0}
    <section class="panel">
      <p class="muted">
        No sensors on the dashboard yet.
        {#if isAdmin}Open a sensor on the Sensors tab and tick <strong>Show on dashboard</strong>.{:else}An admin can
          add sensors from the Sensors tab.{/if}
      </p>
    </section>
  {:else}
    <div class="grid" bind:clientWidth={sensorsW}>
      {#each devices as d, i (d.id)}
        {@const h = history[d.id] ?? []}
        {@const stale = isStale(d, h)}
        {@const ms = metrics(d, h)}
        {@const r = d.last_data}
        {@const from = chartFrom(h)}
        <article class="panel card" class:stale class:editing style={cardStyle(`s:${d.id}`, sensorCols)}>
          <header>
            <button type="button" class="title" onclick={() => onopen(d.id)} title="Open sensor details"
              >{deviceTitle(d)}</button
            >
            <span class="heard small-text" class:quiet={stale} title={new Date(d.last_seen).toLocaleString()}>
              {stale ? 'Quiet · ' : ''}{relTime(d.last_seen, now)}
            </span>
          </header>
          <DeviceIdent device={d} showModel={!!d.name} />

          {#if ms.length > 0}
            <div class="metrics">
              {#each ms as m (m.key)}
                <div class="metric">
                  <div class="value">
                    <span class="num">{m.value.toFixed(m.digits)}</span><span class="unit">{m.unit}</span>
                    {#if m.range}
                      <span class="range small-text">
                        <span title="Highest {rangeLabel(d, from)}, at {at(m.range.hi.t)}"
                          ><span class="hi" aria-label="High">▲</span> {m.range.hi.v.toFixed(m.digits)}</span
                        >
                        <span title="Lowest {rangeLabel(d, from)}, at {at(m.range.lo.t)}"
                          ><span class="lo" aria-label="Low">▼</span> {m.range.lo.v.toFixed(m.digits)}</span
                        >
                      </span>
                    {/if}
                  </div>
                  <div class="label small-text">{m.label} · last {spanLabel(from)}</div>
                  <Sparkline label={m.label} unit={m.unit} digits={m.digits} points={m.points} {from} to={now} />
                </div>
              {/each}
            </div>
          {:else}
            <p class="raw small-text">{readings(r).slice(0, 4).join(' · ') || 'No readings'}</p>
          {/if}

          <footer class="small-text">
            {#if r.battery_ok === 0}
              <span class="battery-low">⚠ Battery low</span>
            {:else if r.battery_ok === 1}
              <span>Battery ok</span>
            {/if}
            {#if typeof r.rssi === 'number'}<span>{r.rssi.toFixed(1)} dB</span>{/if}
            <span>{h.length} readings in 24 h</span>
          </footer>

          {#if editing && isAdmin}
            <div class="edit">
              <button type="button" class="small" disabled={busy || i === 0} onclick={() => move(i, -1)}
                aria-label="Move {deviceTitle(d)} earlier">← Earlier</button
              >
              <button
                type="button"
                class="small"
                disabled={busy || i === devices.length - 1}
                onclick={() => move(i, 1)}
                aria-label="Move {deviceTitle(d)} later">Later →</button
              >
              <button type="button" class="small" disabled={busy} onclick={() => resetRange(d)}
                title="Show the high and low from now on">Reset high/low</button
              >
              <button type="button" class="small danger" disabled={busy || (h.length === 0 && d.count === 0)}
                onclick={() => clearHistory(d)}>Clear history</button
              >
              <button type="button" class="small danger" disabled={busy} onclick={() => unpin(d)}>Remove</button>
            </div>
          {/if}
          {#if editing}<ResizeHandle key="s:{d.id}" cols={sensorCols} label={deviceTitle(d)} />{/if}
        </article>
      {/each}
    </div>
  {/if}
{/if}

<style>
  .head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 12px;
    margin-bottom: 12px;
  }
  .head h2,
  .head h3 {
    margin: 0;
  }
  .head.sub {
    flex-wrap: wrap;
    align-items: center;
  }
  .tools {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    align-items: center;
  }
  .tools .active,
  .seg .active {
    background: var(--accent);
    color: var(--accent-text);
    border-color: var(--accent);
  }
  .seg {
    display: inline-flex;
  }
  .seg button {
    border-radius: 0;
  }
  .seg button:first-child {
    border-radius: 6px 0 0 6px;
  }
  .seg button:last-child {
    border-radius: 0 6px 6px 0;
  }
  .seg button + button {
    margin-left: -1px;
  }
  .cars {
    margin-bottom: 20px;
    display: grid;
    gap: 12px;
  }
  .cars .head {
    margin-bottom: 0;
  }
  .cars-grid {
    grid-template-columns: repeat(auto-fill, minmax(min(100%, 380px), 1fr));
  }
  .sensors-h {
    margin: 0 0 12px;
  }
  .thresholds {
    display: grid;
    gap: 8px;
    font-size: 14px;
  }
  .thresholds input {
    width: 5.5em;
    margin: 0 6px;
  }
  .swatch {
    display: inline-block;
    width: 10px;
    height: 10px;
    border-radius: 2px;
    margin-right: 6px;
  }
  .swatch.amber {
    background: var(--warn);
  }
  .swatch.red {
    background: var(--bad);
  }
  .thresholds .actions {
    display: flex;
    gap: 8px;
  }
  .head .active {
    background: var(--accent);
    color: var(--accent-text);
    border-color: var(--accent);
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(100%, 340px), 1fr));
    gap: 16px;
    align-items: start;
  }
  .card {
    display: flex;
    flex-direction: column;
    gap: 6px;
    min-width: 0;
    position: relative;
  }
  /* A vehicle card's slot in the grid: carries its size and grip. */
  .cell {
    position: relative;
    display: grid;
    min-width: 0;
  }
  .editing {
    outline: 2px dashed color-mix(in srgb, var(--accent) 55%, transparent);
    outline-offset: 2px;
    border-radius: 10px;
  }
  .card.editing,
  .cell.editing > :global(.car) {
    padding-bottom: 30px;
  }
  .edit-hint {
    margin: -4px 0 12px;
    color: var(--muted);
  }
  .card.stale .metrics,
  .card.stale .raw {
    opacity: 0.55;
  }
  header {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 8px;
  }
  .title {
    background: none;
    border: none;
    padding: 0;
    color: var(--text);
    font-size: 17px;
    font-weight: 600;
    text-align: left;
    overflow-wrap: anywhere;
  }
  .title:hover {
    color: var(--accent);
  }
  .heard {
    color: var(--muted);
    white-space: nowrap;
  }
  .heard.quiet {
    color: var(--warn);
  }
  /* The charts share whatever height the card has been given. */
  .metrics {
    flex: 1;
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    grid-auto-rows: 1fr;
    gap: 10px;
    margin-top: 6px;
  }
  .metric {
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  .metric :global(.spark) {
    flex: 1;
  }
  .value {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px;
  }
  .num {
    font-size: 30px;
    font-weight: 600;
    line-height: 1.1;
    font-variant-numeric: tabular-nums;
  }
  .unit {
    color: var(--muted);
    font-size: 15px;
  }
  .range {
    margin-left: auto;
    display: flex;
    gap: 10px;
    color: var(--muted);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
  .range .hi {
    color: var(--bad);
  }
  .range .lo {
    color: var(--accent);
  }
  .label {
    color: var(--muted);
    margin-bottom: 2px;
  }
  .raw {
    margin: 6px 0;
    overflow-wrap: anywhere;
  }
  footer {
    margin-top: auto;
    display: flex;
    flex-wrap: wrap;
    gap: 4px 12px;
    color: var(--muted);
    padding-top: 6px;
    border-top: 1px solid var(--border);
  }
  .battery-low {
    color: var(--bad);
    font-weight: 500;
  }
  .edit {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }
  .edit .danger {
    margin-left: auto;
  }
</style>
