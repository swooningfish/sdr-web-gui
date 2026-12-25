<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type Device, type EventRow, type Ft8Info, type Observer, type RadioState } from '../lib/api';
  import { unsupported } from '../lib/coverage';
  import { formatMHz, relTime } from '../lib/format';
  import { CLOCK_WARN, compass, fromHome, ft8Data, kmText, snrText, type Path } from '../lib/ft8';
  import Ft8Map from './Ft8Map.svelte';

  let {
    isAdmin,
    radio,
    active,
    onsettings,
  }: { isAdmin: boolean; radio: RadioState | null; active: boolean; onsettings: () => void } = $props();

  const WINDOWS = [
    { label: '15 min', ms: 900_000 },
    { label: '1 h', ms: 3600_000 },
    { label: '6 h', ms: 6 * 3600_000 },
    { label: '24 h', ms: 24 * 3600_000 },
  ];
  const LIST_MAX = 300;

  let info = $state<Ft8Info | null>(null);
  /** What FT8 is decoded from: its own dongle, else the main receiver. */
  const source = $derived(info?.own_receiver ? info.receiver : radio);
  let home = $state<Observer | null>(null);
  let stations = $state.raw<Device[]>([]);
  let messages = $state.raw<EventRow[]>([]);
  let windowMs = $state(3600_000);
  let band = $state('');
  let sort = $state<'heard' | 'far'>('heard');
  let query = $state('');
  let selectedId = $state<number | null>(null);
  let history = $state<EventRow[]>([]);
  let tuneHz = $state(14_074_000);
  let err = $state<string | null>(null);
  let now = $state(Date.now());

  const heardBands = $derived([...new Set(stations.map((d) => ft8Data(d).band).filter((b): b is string => !!b))]);
  const visible = $derived.by(() => {
    const q = query.trim().toLowerCase();
    const list = stations
      .filter(
        (d) =>
          d.last_seen >= now - windowMs &&
          (!band || ft8Data(d).band === band) &&
          (!q || `${d.dev_id ?? ''} ${ft8Data(d).message ?? ''}`.toLowerCase().includes(q)),
      )
      .map((d) => ({ d, path: fromHome(d, home) }));
    if (sort === 'far') list.sort((a, b) => (b.path?.km ?? -1) - (a.path?.km ?? -1));
    else list.sort((a, b) => b.d.last_seen - a.d.last_seen);
    return list;
  });
  const onMap = $derived(visible.map((v) => v.d));
  const farthest = $derived(
    visible.reduce<{ d: Device; path: Path } | null>(
      (best, v) => (v.path && v.path.km > (best?.path.km ?? 0) ? { d: v.d, path: v.path } : best),
      null,
    ),
  );
  const selected = $derived(stations.find((d) => d.id === selectedId) ?? null);
  const selectedPath = $derived(selected ? fromHome(selected, home) : null);
  const listening = $derived(info?.status.bands.filter((b) => b.enabled && b.in_band) ?? []);
  const clock = $derived(info?.status.clock_offset ?? null);
  const tuneWhy = $derived(unsupported(radio, tuneHz));

  // Up to 40 stations arrive at once every 15 s: gather them, then redraw once.
  let pending: { device: Device; event: EventRow }[] = [];
  let timer: ReturnType<typeof setTimeout> | undefined;
  /** Called by App for every live FT8 message. */
  export function push(device: Device, event: EventRow) {
    pending.push({ device, event });
    timer ??= setTimeout(flush, 250);
  }
  function flush() {
    timer = undefined;
    const got = pending;
    pending = [];
    now = Date.now();
    const newest = new Map(got.map((g) => [g.device.id, g.device]));
    stations = [...newest.values(), ...stations.filter((d) => !newest.has(d.id))];
    messages = [...got.map((g) => g.event).reverse(), ...messages].slice(0, 200);
    const mine = got.filter((g) => g.device.id === selectedId).map((g) => g.event);
    if (mine.length) history = [...mine.reverse(), ...history].slice(0, 200);
  }

  function fail(e: unknown) {
    err = e instanceof Error ? e.message : String(e);
  }

  onMount(() => {
    (async () => {
      try {
        const [i, d, ev] = await Promise.all([api.ft8(), api.ft8Stations(), api.events(200, 'ft8')]);
        info = i;
        tuneHz = i.config.receiver_hz;
        stations = d;
        messages = ev;
      } catch (e) {
        fail(e);
      }
    })();
    return () => clearTimeout(timer);
  });

  // Status, while the page is showing.
  $effect(() => {
    if (!active) return;
    const poll = async () => {
      now = Date.now();
      try {
        info = await api.ft8();
        home = (await api.schedule()).status.location;
      } catch {
        /* keep the last status */
      }
    };
    poll();
    const t = setInterval(poll, 5000);
    return () => clearInterval(t);
  });

  async function select(id: number) {
    if (selectedId === id) return;
    selectedId = id;
    history = [];
    try {
      const h = await api.deviceEvents(id, { since: Date.now() - 24 * 3600_000, limit: 200 });
      if (selectedId === id) history = h;
    } catch (e) {
      fail(e);
    }
  }

  async function tune() {
    err = null;
    try {
      // Off centre, clear of the dongle's DC spike.
      await api.configure({ center_hz: tuneHz + 250_000, sample_rate: 1_024_000 });
    } catch (e) {
      fail(e);
    }
  }

  const time = (ms: number) => new Date(ms).toLocaleTimeString();
  const pathText = (p: Path) => `${kmText(p.km)} ${compass(p.bearing)}`;
</script>

<div class="ft8">
  <section class="panel">
    <div class="head">
      <h2>FT8</h2>
      {#if info}
        <div class="status small-text">
          {#if info.status.error}
            <span class="pill"><span class="dot bad"></span>{info.status.error}</span>
          {:else if !info.status.enabled}
            <span class="pill"><span class="dot"></span>Off</span>
          {:else}
            {#each listening as b (b.frequency_hz)}
              <span class="pill">
                <span class="dot ok"></span>
                {b.label} {formatMHz(b.frequency_hz, 3)} · {b.last_count === null
                  ? 'waiting for a full 15 s slot'
                  : `${b.last_count} message${b.last_count === 1 ? '' : 's'} in the last slot`}
              </span>
            {:else}
              <span class="pill"><span class="dot"></span>Idle: not tuned to an FT8 band</span>
            {/each}
          {/if}
          {#if info.own_receiver}<span class="pill" title={info.receiver.device ?? ''}>Own receiver</span>{/if}
          {#if isAdmin}<button type="button" class="small" onclick={onsettings}>FT8 settings</button>{/if}
        </div>
      {/if}
    </div>
    {#if clock !== null && Math.abs(clock) >= CLOCK_WARN}
      <p class="error small-text">
        The server's clock looks {Math.abs(clock).toFixed(1)} s {clock > 0 ? 'fast' : 'slow'} compared with the stations heard. FT8
        needs it right to about a second: check its time synchronisation (NTP).
      </p>
    {/if}
    {#if info && isAdmin && radio?.can_tune && !info.own_receiver && info.status.enabled && !listening.length}
      <div class="tune">
        <label for="ft8-tune">Tune the main receiver to</label>
        <select id="ft8-tune" bind:value={tuneHz}>
          {#each info.config.bands.filter((b) => b.enabled) as b (b.frequency_hz)}
            <option value={b.frequency_hz}>{b.label} ({formatMHz(b.frequency_hz, 3)})</option>
          {/each}
        </select>
        <button type="button" class="small primary" disabled={!!tuneWhy} onclick={tune}>Tune</button>
        {#if tuneWhy}<span class="muted small-text">{tuneWhy}</span>{/if}
      </div>
    {/if}
    <div class="filters">
      <input type="search" placeholder="Filter by callsign or message" bind:value={query} aria-label="Filter FT8 stations" />
      {#if heardBands.length > 1}
        <select bind:value={band} aria-label="Band">
          <option value="">All bands</option>
          {#each heardBands as b (b)}<option value={b}>{b}</option>{/each}
        </select>
      {/if}
      <div class="seg" role="group" aria-label="Time window">
        {#each WINDOWS as w (w.ms)}
          <button type="button" class="small" class:active={windowMs === w.ms} onclick={() => (windowMs = w.ms)}>{w.label}</button>
        {/each}
      </div>
    </div>
    <p class="muted small-text summary">
      {visible.length} station{visible.length === 1 ? '' : 's'}{#if farthest}, farthest
        <button type="button" class="link" onclick={() => select(farthest!.d.id)}>{farthest.d.dev_id}</button>
        at {kmText(farthest.path.km)}{/if}{#if info && !home}. Set the station location in Settings → Passes to see distances{/if}
    </p>
    {#if err}<p class="error">{err}</p>{/if}
  </section>

  <div class="main">
    <section class="panel map-panel">
      {#if info}
        <Ft8Map stations={onMap} {selectedId} tileUrl={info.map_tiles} onselect={select} {home} />
      {/if}
    </section>

    <aside class="panel side">
      {#if selected}
        {@const s = ft8Data(selected)}
        <div class="head">
          <h2>{selected.dev_id}</h2>
          <button type="button" class="small" onclick={() => (selectedId = null)}>Back to list</button>
        </div>
        <dl class="small-text">
          <dt>Distance</dt>
          <dd>
            {#if selectedPath}{pathText(selectedPath)} ({Math.round(selectedPath.bearing)}°)
            {:else if selected.lat === null}hasn't sent its locator{:else}station location not set{/if}
          </dd>
          <dt>Band</dt><dd>{s.band}</dd>
          <dt>Signal</dt><dd>{snrText(s.snr)} SNR</dd>
          <dt>Last heard</dt><dd>{relTime(selected.last_seen, now)}</dd>
          <dt>Messages</dt><dd>{selected.count}</dd>
        </dl>
        <h3>Messages (24 h)</h3>
        <ul class="raw">
          {#each history as ev (ev.id)}
            <li>
              <span class="muted">{time(ev.ts)}</span>
              <span class="snr">{snrText(ev.snr ?? undefined)}</span>
              <span>{ev.data.message}</span>
            </li>
          {/each}
        </ul>
      {:else}
        <div class="head">
          <h2>Stations</h2>
          <select bind:value={sort} aria-label="Sort stations">
            <option value="heard">Latest first</option>
            <option value="far">Farthest first</option>
          </select>
        </div>
        {#if !visible.length}<p class="muted small-text">No stations heard in this window yet.</p>{/if}
        <ul class="stations">
          {#each visible.slice(0, LIST_MAX) as { d, path } (d.id)}
            {@const s = ft8Data(d)}
            <li>
              <button type="button" class="station" onclick={() => select(d.id)}>
                <span class="row">
                  <strong>{d.dev_id}</strong>
                  <span class="muted small-text">{relTime(d.last_seen, now)}</span>
                </span>
                <span class="muted small-text">
                  {[path ? pathText(path) : d.lat === null ? 'no locator' : '', s.band, snrText(s.snr)].filter(Boolean).join(' · ')}
                </span>
              </button>
            </li>
          {/each}
        </ul>
        {#if visible.length > LIST_MAX}
          <p class="muted small-text">Showing {LIST_MAX} of {visible.length}: filter to see the rest. All are on the map.</p>
        {/if}
      {/if}
    </aside>
  </div>

  <section class="panel">
    <h2>Message log</h2>
    {#if !messages.length}<p class="muted small-text">Decoded messages appear here every 15 seconds.</p>{/if}
    <ul class="raw log">
      {#each messages as ev (ev.id)}
        <li>
          <span class="muted">{time(ev.ts)}</span>
          <span class="muted band">{ev.data.band}</span>
          <span class="snr">{snrText(ev.snr ?? undefined)}</span>
          <button type="button" class="link" onclick={() => select(ev.device_id)}>{ev.data.message}</button>
        </li>
      {/each}
    </ul>
  </section>
</div>

<style>
  .ft8 {
    display: grid;
    gap: 16px;
  }
  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    justify-content: space-between;
    gap: 6px 12px;
  }
  .status,
  .tune,
  .filters {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }
  .tune {
    margin: 8px 0;
    font-size: 14px;
  }
  .pill {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 2px 9px;
    border: 1px solid var(--border);
    border-radius: 999px;
  }
  .filters input {
    flex: 1 1 200px;
    min-width: 0;
  }
  .summary {
    margin: 8px 0 0;
  }
  .seg {
    display: flex;
    gap: 4px;
  }
  .seg .active {
    background: var(--accent);
    color: var(--accent-text);
    border-color: var(--accent);
  }
  .main {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 380px;
    gap: 16px;
    align-items: stretch;
  }
  .map-panel {
    padding: 6px;
    min-height: 560px;
    display: flex;
  }
  .side {
    min-width: 0;
    max-height: 760px;
    overflow-y: auto;
  }
  .stations,
  .raw {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .station {
    display: grid;
    gap: 2px;
    width: 100%;
    text-align: left;
    background: none;
    border: none;
    border-bottom: 1px solid var(--border);
    border-radius: 0;
    padding: 8px 4px;
  }
  .station:hover {
    background: var(--surface-2);
  }
  .row {
    display: flex;
    justify-content: space-between;
    gap: 8px;
  }
  dl {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 2px 12px;
    margin: 0 0 12px;
  }
  dt {
    color: var(--muted);
  }
  dd {
    margin: 0;
  }
  h3 {
    margin: 16px 0 6px;
    font-size: 15px;
  }
  .raw li {
    display: flex;
    gap: 10px;
    align-items: baseline;
    font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
    font-size: 12.5px;
    padding: 3px 0;
    border-bottom: 1px solid var(--border);
    overflow-wrap: anywhere;
  }
  .snr {
    flex: none;
    width: 4.5em;
    text-align: right;
  }
  .band {
    flex: none;
    width: 3.5em;
  }
  .log {
    max-height: 320px;
    overflow-y: auto;
  }
  button.link {
    background: none;
    border: none;
    padding: 0;
    color: var(--text);
    font: inherit;
    text-align: left;
    overflow-wrap: anywhere;
    min-width: 0;
  }
  .summary button.link {
    text-decoration: underline;
  }
  button.link:hover {
    color: var(--accent);
  }
  @media (max-width: 1000px) {
    .main {
      grid-template-columns: minmax(0, 1fr);
    }
    .map-panel {
      min-height: 420px;
    }
  }
</style>
