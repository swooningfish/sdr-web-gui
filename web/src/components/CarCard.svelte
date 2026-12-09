<script lang="ts">
  import type { Car, Device, TpmsThresholds, Wheel } from '../lib/api';
  import { relTime } from '../lib/format';
  import {
    WHEELS,
    formatPressure,
    matchDevice,
    pressureRange,
    rangeStart,
    readingKpa,
    readingTempC,
    recommendedKpa,
    tyreStatus,
    unitInfo,
    worstLevel,
    type PressurePoint,
    type PressureUnit,
  } from '../lib/tpms';

  let {
    car,
    devices,
    thresholds,
    unit,
    now,
    isAdmin,
    history = {},
    busy = false,
    onedit,
    onresetrange,
    onopen,
  }: {
    car: Car;
    devices: Device[];
    thresholds: TpmsThresholds;
    unit: PressureUnit;
    now: number;
    isAdmin: boolean;
    /** Each fitted sensor's pressures over the last 24 h (by device id). */
    history?: Record<number, PressurePoint[]>;
    busy?: boolean;
    onedit: () => void;
    /** Start every tyre's high and low afresh from now. */
    onresetrange?: () => void;
    onopen: (id: number) => void;
  } = $props();

  const tyres = $derived(
    WHEELS.map((w) => {
      const tyre = car.tyres[w.id];
      const dev = matchDevice(tyre, devices);
      const kpa = dev ? readingKpa(dev.last_data) : null;
      const rec = recommendedKpa(car, w.id);
      const status = tyreStatus(dev ? { kpa, at: dev.last_seen } : null, rec, thresholds, now, !!tyre?.sensor);
      return {
        ...w,
        tyre,
        dev,
        kpa,
        temp: dev ? readingTempC(dev.last_data) : null,
        battery: dev?.last_data.battery_ok,
        since: rangeStart(now - 24 * 3600_000, dev?.range_from),
        range: dev ? pressureRange(history[dev.id] ?? [], rangeStart(now - 24 * 3600_000, dev.range_from)) : null,
        rec,
        status,
      };
    }),
  );
  const byWheel = $derived(Object.fromEntries(tyres.map((t) => [t.id, t])) as Record<Wheel, (typeof tyres)[number]>);
  /** The spare only shows once it has a sensor or a pressure of its own. */
  const showSpare = $derived(!!(car.tyres.spare?.sensor || car.tyres.spare?.kpa));
  const shown = $derived(tyres.filter((t) => t.id !== 'spare' || showSpare));
  const level = $derived(worstLevel(shown.map((t) => t.status.level)));
  const warnings = $derived(shown.filter((t) => t.status.level === 'amber' || t.status.level === 'red'));
  const heard = $derived(shown.filter((t) => t.kpa !== null));
  /** Every reading is old: the car's probably parked away or asleep. */
  const allStale = $derived(heard.length > 0 && heard.every((t) => t.status.stale));
  const lastHeard = $derived(Math.max(0, ...heard.map((t) => t.dev?.last_seen ?? 0)));
  const fitted = $derived(shown.filter((t) => t.tyre?.sensor).length);
  const u = $derived(unitInfo(unit));

  /** What a tyre's high and low cover. */
  function rangeLabel(since: number): string {
    return since > now - 24 * 3600_000 ? `since reset at ${at(since)}` : 'in the last 24 h';
  }

  function at(t: number): string {
    return new Date(t).toLocaleString([], { weekday: 'short', hour: '2-digit', minute: '2-digit' });
  }
</script>

{#snippet tyreBox(id: Wheel)}
  {@const t = byWheel[id]}
  <div
    class="tyre {t.status.level}"
    class:stale={t.status.stale}
    data-wheel={id}
    data-level={t.status.level}
    data-stale={t.status.stale}
    aria-label="{t.long}: {t.kpa !== null ? `${formatPressure(t.kpa, unit)} ${u.label}` : 'no pressure'}, {t.status
      .reason}"
  >
    <div class="tyre-head">
      <span class="pos">{t.label}</span>
      {#if t.status.level === 'amber' || t.status.level === 'red'}
        <span class="flag" aria-hidden="true">{t.status.level === 'red' ? '⛔' : '⚠'}</span>
      {/if}
    </div>
    {#if !t.tyre?.sensor}
      <div class="none small-text">No sensor</div>
    {:else if t.kpa === null}
      <div class="p"><span class="num">—</span></div>
      <div class="small-text none">{t.status.reason}</div>
    {:else}
      <div class="p">
        <span class="num">{formatPressure(t.kpa, unit)}</span><span class="unit">{u.label}</span>
      </div>
      <div class="small-text detail">
        {#if t.temp !== null}<span>{t.temp.toFixed(0)} °C</span>{/if}
        {#if t.dev}
          <button type="button" class="age" title="Open sensor · {new Date(t.dev.last_seen).toLocaleString()}"
            onclick={() => t.dev && onopen(t.dev.id)}>{relTime(t.dev.last_seen, now)}</button
          >
        {/if}
      </div>
      {#if t.range}
        <div class="small-text hilo" data-testid="tyre-range">
          <span title="Highest {rangeLabel(t.since)}, at {at(t.range.hi.t)}"
            ><span class="hi" aria-label="High">▲</span> {formatPressure(t.range.hi.kpa, unit)}</span
          >
          <span title="Lowest {rangeLabel(t.since)}, at {at(t.range.lo.t)}"
            ><span class="lo" aria-label="Low">▼</span> {formatPressure(t.range.lo.kpa, unit)}</span
          >
        </div>
      {/if}
      {#if t.status.level !== 'ok'}<div class="small-text why">{t.status.reason}</div>{/if}
      {#if t.battery === 0}<div class="small-text why">Battery low</div>{/if}
    {/if}
    <div class="rec small-text" title="Recommended">rec {formatPressure(t.rec, unit)}</div>
  </div>
{/snippet}

<article class="panel car {level}" data-testid="car-card" data-level={level}>
  <header>
    <div class="titles">
      <h3>{car.name}</h3>
      {#if car.reg}<span class="reg">{car.reg}</span>{/if}
    </div>
    {#if isAdmin}
      <div class="head-actions">
        {#if onresetrange && fitted > 0}
          <button type="button" class="small" disabled={busy} onclick={onresetrange}
            title="Show each tyre's high and low from now on">Reset high/low</button
          >
        {/if}
        <button type="button" class="small" onclick={onedit}>Edit</button>
      </div>
    {/if}
  </header>

  <p class="summary {level}" role="status" data-testid="car-summary">
    {#if fitted === 0}
      No sensors assigned yet{isAdmin ? ' — Edit to pick them' : ''}.
    {:else if heard.length === 0}
      Waiting for the sensors to be heard.
    {:else if warnings.length === 0}
      <span class="dot ok"></span>
      {heard.length === fitted ? `All ${fitted} tyres OK` : `${heard.length} of ${fitted} tyres heard, OK`}
    {:else}
      <span aria-hidden="true">{level === 'red' ? '⛔' : '⚠'}</span>
      {warnings.map((w) => `${w.label} ${w.status.reason}`).join(' · ')}
    {/if}
    {#if allStale}<span class="asof">· last heard {relTime(lastHeard, now)}</span>{/if}
  </p>

  <div class="overlay">
    <div class="side left">
      {@render tyreBox('fl')}
      {@render tyreBox('rl')}
    </div>
    <svg class="body" viewBox="0 0 100 200" role="img" aria-label="{car.name}, seen from above, front at the top">
      <!-- Wheels first, under the body's edge. -->
      {#each [['fl', 6, 34], ['fr', 82, 34], ['rl', 6, 138], ['rr', 82, 138]] as [w, x, y] (w)}
        <rect class="wheel {byWheel[w as Wheel].status.level}" x={x as number} y={y as number} width="12" height="30" rx="3" />
      {/each}
      <path
        class="shell"
        d="M30 8 Q50 2 70 8 Q84 12 85 30 L86 170 Q86 192 66 195 Q50 197 34 195 Q14 192 14 170 L15 30 Q16 12 30 8 Z"
      />
      <path class="glass" d="M24 62 Q50 50 76 62 L72 84 Q50 78 28 84 Z" />
      <path class="glass" d="M28 150 Q50 155 72 150 L75 168 Q50 176 25 168 Z" />
      <rect class="roof" x="27" y="88" width="46" height="58" rx="6" />
      <path class="lamp" d="M22 14 L34 10 L32 16 Z M78 14 L66 10 L68 16 Z" />
    </svg>
    <div class="side right">
      {@render tyreBox('fr')}
      {@render tyreBox('rr')}
    </div>
  </div>
  {#if showSpare}
    <div class="spare">{@render tyreBox('spare')}</div>
  {/if}
</article>

<style>
  .car {
    display: grid;
    gap: 8px;
    min-width: 0;
    border-left: 4px solid var(--border);
  }
  .car.ok {
    border-left-color: var(--ok);
  }
  .car.amber {
    border-left-color: var(--warn);
  }
  .car.red {
    border-left-color: var(--bad);
  }
  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }
  .head-actions {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 6px;
  }
  .titles {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 10px;
    min-width: 0;
  }
  h3 {
    margin: 0;
    font-size: 17px;
    overflow-wrap: anywhere;
  }
  /* A UK number plate, roughly. */
  .reg {
    font-family: 'Arial Narrow', Arial, sans-serif;
    font-weight: 700;
    letter-spacing: 0.06em;
    padding: 1px 8px;
    border-radius: 4px;
    background: #f7d117;
    color: #111;
    border: 1px solid #00000055;
    font-size: 14px;
  }
  .summary {
    margin: 0;
    font-size: 14px;
    display: flex;
    align-items: center;
    gap: 6px;
    color: var(--muted);
  }
  .summary.amber {
    color: var(--warn);
    font-weight: 600;
  }
  .summary.red {
    color: var(--bad);
    font-weight: 600;
  }
  .overlay {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(64px, 96px) minmax(0, 1fr);
    gap: 8px;
    align-items: stretch;
  }
  .side {
    display: grid;
    grid-template-rows: 1fr 1fr;
    gap: 8px;
  }
  .body {
    width: 100%;
    height: auto;
    align-self: center;
  }
  .shell {
    fill: var(--surface-2);
    stroke: var(--muted);
    stroke-width: 1.5;
  }
  .glass {
    fill: color-mix(in srgb, var(--accent) 25%, transparent);
    stroke: var(--muted);
    stroke-width: 0.8;
  }
  .roof {
    fill: var(--surface);
    stroke: var(--border);
  }
  .lamp {
    fill: var(--muted);
  }
  .wheel {
    fill: var(--muted);
    opacity: 0.6;
  }
  .wheel.ok {
    fill: var(--ok);
    opacity: 1;
  }
  .wheel.amber {
    fill: var(--warn);
    opacity: 1;
  }
  .wheel.red {
    fill: var(--bad);
    opacity: 1;
  }
  .tyre {
    display: flex;
    flex-direction: column;
    gap: 1px;
    padding: 6px 8px;
    border-radius: 8px;
    border: 2px solid var(--border);
    background: var(--surface-2);
    min-width: 0;
  }
  .right .tyre {
    text-align: right;
    align-items: flex-end;
  }
  .tyre.ok {
    border-color: color-mix(in srgb, var(--ok) 60%, var(--border));
  }
  .tyre.amber {
    border-color: var(--warn);
    background: color-mix(in srgb, var(--warn) 16%, var(--surface-2));
  }
  .tyre.red {
    border-color: var(--bad);
    background: color-mix(in srgb, var(--bad) 16%, var(--surface-2));
  }
  .tyre-head {
    display: flex;
    gap: 6px;
    align-items: center;
    font-weight: 600;
    color: var(--muted);
    font-size: 12px;
    letter-spacing: 0.04em;
  }
  .p {
    display: flex;
    align-items: baseline;
    gap: 3px;
  }
  .num {
    font-size: 24px;
    font-weight: 600;
    line-height: 1.1;
    font-variant-numeric: tabular-nums;
  }
  .unit {
    color: var(--muted);
    font-size: 13px;
  }
  .detail {
    display: flex;
    flex-wrap: wrap;
    gap: 0 8px;
    color: var(--muted);
  }
  .right .detail {
    justify-content: flex-end;
  }
  .hilo {
    display: flex;
    flex-wrap: wrap;
    gap: 0 8px;
    color: var(--muted);
    font-variant-numeric: tabular-nums;
  }
  .hilo > span {
    white-space: nowrap;
  }
  .right .hilo {
    justify-content: flex-end;
  }
  .spare .hilo {
    justify-content: center;
  }
  .hilo .hi {
    color: var(--bad);
  }
  .hilo .lo {
    color: var(--accent);
  }
  .age {
    background: none;
    border: 0;
    padding: 0;
    color: inherit;
    font-size: inherit;
    text-decoration: underline dotted;
  }
  .age:hover {
    color: var(--accent);
  }
  .why {
    font-weight: 600;
  }
  /* By the tyre's own level, not the car's (an amber tyre on a red car). */
  .tyre.amber .why {
    color: var(--warn);
  }
  .tyre.red .why {
    color: var(--bad);
  }
  .none {
    color: var(--muted);
    padding: 6px 0;
  }
  /* An old reading: still shown, and still coloured if low, but faded. */
  .tyre.stale .p,
  .tyre.stale .detail {
    opacity: 0.6;
  }
  .summary .asof {
    font-weight: 400;
    color: var(--muted);
  }
  .rec {
    color: var(--muted);
    margin-top: auto;
    font-size: 11px;
  }
  .spare {
    display: grid;
    grid-template-columns: minmax(0, 220px);
    justify-content: center;
  }
  .spare .tyre {
    align-items: center;
    text-align: center;
  }
</style>
