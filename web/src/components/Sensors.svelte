<script lang="ts">
  import { onMount } from 'svelte';
  import {
    api,
    ApiError,
    type Device,
    type Car,
    type DevicePatch,
    type DeviceSeries,
    type EventRow,
    type RadioState,
    type Rtl433Info,
  } from '../lib/api';
  import {
    CHART_FIELDS,
    DEFAULT_DISTANCE,
    calibrateRef,
    deviceLabel,
    deviceTitle,
    estimateDistance,
    formatDistance,
    medianRssi,
    readings,
    series,
  } from '../lib/sensors';
  import { fittedText, fittedTo } from '../lib/tpms';
  import TimeChart from './TimeChart.svelte';
  import DeviceIdent from './DeviceIdent.svelte';
  import PacketDebug from './PacketDebug.svelte';
  import { unsupported } from '../lib/coverage';
  import { formatMHz, formatRate, relTime } from '../lib/format';
  import { Selection } from '../lib/selection.svelte';
  import { indeterminate, nearEnd } from '../lib/actions';
  import { confirmAsk } from '../lib/confirm.svelte';

  let { isAdmin, radio }: { isAdmin: boolean; radio: RadioState | null } = $props();
  const canCopy = typeof navigator !== 'undefined' && !!navigator.clipboard;
  let copied = $state(false);

  let devices = $state<Device[]>([]);
  let feed = $state<{ device: Device; event: EventRow }[]>([]);
  let info = $state<Rtl433Info | null>(null);
  let denied = $state(false);
  let err = $state<string | null>(null);
  let query = $state('');
  let kind = $state<'all' | 'tpms' | 'other'>('all');
  let trackedOnly = $state(false);
  let selectedId = $state<number | null>(null);
  /** The selected device's packets in the range, newest first, loaded a page at a time. */
  let history = $state<EventRow[]>([]);
  let histMore = $state(false);
  let histLoading = $state(false);
  /** Every packet in the range, for charts over short ranges. */
  let chartEvents = $state<EventRow[]>([]);
  /** Averaged readings for charts over long ranges (null = use chartEvents). */
  let averaged = $state<DeviceSeries | null>(null);
  let chartsLoading = $state(false);
  /** Packet picked from the history for the debug view; null = the latest. */
  let inspectId = $state<number | null>(null);
  /** The selected device's next burst will be saved ("log next burst"). */
  let burstArmed = $state(false);
  const inspected = $derived(
    (inspectId !== null ? history.find((e) => e.id === inspectId) : undefined) ?? history[0] ?? null,
  );
  let now = $state(Date.now());
  const DAY = 24 * 3600_000;
  const RANGES = [
    { label: '1 h', ms: 3600_000 },
    { label: '24 h', ms: DAY },
    { label: '7 days', ms: 7 * DAY },
    { label: '30 days', ms: 30 * DAY },
    { label: '4 months', ms: 122 * DAY },
  ];
  /** Ranges longer than this chart averages instead of every packet. */
  const RAW_MAX = 8 * DAY;
  const HISTORY_PAGE = 100;
  /** How far back the date pickers go (tracked sensors keep about 5 years). */
  const YEARS_BACK = 5;
  /** A preset range ending now, or null for the dates picked below. */
  let rangeMs = $state<number | null>(DAY);
  let customFrom = $state('');
  let customTo = $state('');
  /** "2026-11-18" for a local date. */
  const isoDay = (d: Date) =>
    `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`;
  const today = $derived(isoDay(new Date(now)));
  const earliest = $derived.by(() => {
    const d = new Date(now);
    d.setFullYear(d.getFullYear() - YEARS_BACK);
    return isoDay(d);
  });
  /** Local midnight at the start of a picked day. */
  const dayStart = (s: string) => {
    const [y, m, d] = s.split('-').map(Number);
    return new Date(y, m - 1, d).getTime();
  };
  /**
   * The time window shown: presets slide with the clock; picked dates run from
   * the start of the first day to the end of the last. `live` = it reaches now,
   * so new packets belong in it.
   */
  const win = $derived.by(() => {
    if (rangeMs !== null) return { from: now - rangeMs, to: now, live: true };
    const from = customFrom ? dayStart(customFrom) : now - DAY;
    const end = customTo ? dayStart(customTo) + DAY : now;
    return { from, to: Math.min(end, Math.max(now, from + 1)), live: end >= now };
  });
  const span = $derived(win.to - win.from);
  let nameInput = $state('');
  let busy = $state(false);

  const selected = $derived(devices.find((d) => d.id === selectedId) ?? null);
  /** Cars on the dashboard, to show which tyre a TPMS sensor is on. */
  let cars = $state<Car[]>([]);
  const selFitted = $derived(selected ? fittedTo(selected, cars) : null);
  const shown = $derived.by(() => {
    const q = query.trim().toLowerCase();
    return devices.filter(
      (d) =>
        (kind === 'all' || (kind === 'tpms') === (d.kind === 'TPMS')) &&
        (!trackedOnly || d.tracked) &&
        (!q || `${deviceLabel(d)} ${d.model} ${d.dev_id ?? ''}`.toLowerCase().includes(q)),
    );
  });
  const tpmsCount = $derived(devices.filter((d) => d.kind === 'TPMS').length);

  // Sorting (remembered per browser).
  type SortKey = 'name' | 'signal' | 'seen' | 'count';
  const SORT_PREF = 'sdr.sensors.sort';
  const savedSort = (() => {
    try {
      return JSON.parse(localStorage.getItem(SORT_PREF) ?? 'null') as { key: SortKey; dir: 1 | -1 } | null;
    } catch {
      return null;
    }
  })();
  let sortKey = $state<SortKey>(savedSort?.key ?? 'seen');
  let sortDir = $state<1 | -1>(savedSort?.dir ?? -1);
  function sortBy(k: SortKey) {
    if (sortKey === k) sortDir = sortDir === 1 ? -1 : 1;
    else {
      sortKey = k;
      sortDir = k === 'name' ? 1 : -1; // names A→Z, numbers biggest/newest first
    }
    try {
      localStorage.setItem(SORT_PREF, JSON.stringify({ key: sortKey, dir: sortDir }));
    } catch {
      /* not available */
    }
  }
  const rssi = (d: Device) => (typeof d.last_data.rssi === 'number' ? d.last_data.rssi : null);
  const sorted = $derived.by(() => {
    const key = (d: Device): number | string | null =>
      sortKey === 'name' ? deviceTitle(d).toLowerCase() : sortKey === 'signal' ? rssi(d) : sortKey === 'count' ? d.count : d.last_seen;
    return [...shown].sort((a, b) => {
      const x = key(a);
      const y = key(b);
      // Devices without a value (e.g. no signal level) always go last.
      if (x === null || y === null) return x === y ? 0 : x === null ? 1 : -1;
      const c = typeof x === 'string' ? x.localeCompare(y as string) : (x as number) - (y as number);
      return c * sortDir || b.last_seen - a.last_seen;
    });
  });
  const ariaSort = (k: SortKey) => (sortKey === k ? (sortDir === 1 ? 'ascending' : 'descending') : 'none');
  const arrow = (k: SortKey) => (sortKey === k ? (sortDir === 1 ? '▲' : '▼') : '');

  // Multi-select (admins) for bulk delete.
  const sel = new Selection();
  const order = $derived(sorted.map((d) => d.id));
  $effect(() => sel.keepOnly(devices.map((d) => d.id)));

  async function removeSelected() {
    const ids = sel.list();
    if (!ids.length) return;
    const readingsTotal = devices.filter((d) => sel.has(d.id)).reduce((n, d) => n + d.count, 0);
    if (!(await confirmAsk(`Delete ${ids.length} device${ids.length === 1 ? '' : 's'} and ${readingsTotal} readings? This cannot be undone.`, { ok: 'Delete', danger: true })))
      return;
    try {
      await api.deleteDevices(ids);
      const gone = new Set(ids);
      devices = devices.filter((d) => !gone.has(d.id));
      feed = feed.filter((f) => !gone.has(f.device.id));
      if (selectedId !== null && gone.has(selectedId)) selectedId = null;
      sel.clear();
    } catch (e) {
      fail(e);
    }
  }
  // Distance estimate from signal level (log-distance path loss model).
  const model = $derived(info?.distance ?? DEFAULT_DISTANCE);
  /** With tuner AGC the level isn't comparable between packets, let alone a range. */
  const agc = $derived(radio?.settings.gain_db === null);
  const distTitle = $derived(
    `Rough estimate from signal level (${model.ref_db} dB at 1 m, path loss exponent ${model.exponent}). ` +
      'Walls, antennas and each sensor\'s transmit power change it a lot; calibrate it from a sensor at a known distance.' +
      (agc ? ' The radio is on automatic gain, so levels drift and the estimate is unreliable.' : ''),
  );
  const dist = (rssi: number) => formatDistance(estimateDistance(rssi, model));
  const selRssi = $derived(medianRssi(history));
  /** Every field the charts can show, for the averaged series request. */
  const CHART_KEYS = [...new Set(CHART_FIELDS.map((f) => f.key))];
  let calInput = $state('');
  let expInput = $state('');
  let calMsg = $state<string | null>(null);
  $effect(() => {
    expInput = String(model.exponent);
  });

  async function saveModel(m: { ref_db: number; exponent: number }) {
    calMsg = null;
    try {
      const saved = await api.setDistanceModel({ ref_db: Math.round(m.ref_db * 10) / 10, exponent: m.exponent });
      if (info) info = { ...info, distance: saved };
      calMsg = 'Saved';
    } catch (e) {
      calMsg = e instanceof Error ? e.message : String(e);
    }
  }

  function calibrate(e: SubmitEvent) {
    e.preventDefault();
    const metres = Number(calInput);
    const exponent = Number(expInput);
    if (!(exponent >= 1 && exponent <= 6)) {
      calMsg = 'Path loss exponent must be between 1 and 6';
      return;
    }
    if (calInput.trim() === '') {
      saveModel({ ref_db: model.ref_db, exponent });
      return;
    }
    if (!(metres > 0) || selRssi === null) {
      calMsg = selRssi === null ? 'No signal levels to calibrate from' : 'Enter the distance in metres';
      return;
    }
    saveModel({ ref_db: calibrateRef(selRssi, metres, exponent), exponent });
    calInput = '';
  }

  const charts = $derived(
    CHART_FIELDS.map((f) => ({
      ...f,
      points: averaged ? (averaged.fields[f.key] ?? []) : series(chartEvents, f.key),
    })).filter((c) => c.points.length > 0),
  );
  /** "6 h", "2 days": how much each averaged point covers. */
  const stepText = (ms: number) =>
    ms >= 2 * DAY ? `${Math.round(ms / DAY)} days` : ms >= 2 * 3600_000 ? `${Math.round(ms / 3600_000)} h` : `${Math.max(1, Math.round(ms / 60_000))} min`;
  const csvHref = $derived(
    selectedId === null ? '' : api.deviceCsvUrl(selectedId, win.from, win.live ? undefined : win.to),
  );

  /** Called by App for every live event from the WebSocket. */
  export function push(device: Device, event: EventRow) {
    const i = devices.findIndex((d) => d.id === device.id);
    if (i >= 0) devices.splice(i, 1);
    devices.unshift(device);
    // An event sent again (a burst saved with it from a repeat) replaces itself.
    const again = feed.some((f) => f.event.id === event.id) || history.some((e) => e.id === event.id);
    if (again) {
      feed = feed.map((f) => (f.event.id === event.id ? { device, event } : f));
    } else {
      feed = [{ device, event }, ...feed].slice(0, 50);
    }
    if (selectedId === device.id) {
      now = Date.now(); // keep the newest point inside the chart's time range
      if (again) {
        history = history.map((e) => (e.id === event.id ? event : e));
        chartEvents = chartEvents.map((e) => (e.id === event.id ? event : e));
      } else if (win.live) {
        history = [event, ...history];
        if (!averaged) chartEvents = [event, ...chartEvents];
      }
      if (event.burst) burstArmed = false;
    }
  }

  function fail(e: unknown) {
    if (e instanceof ApiError && e.status === 403) denied = true;
    else err = e instanceof Error ? e.message : String(e);
  }

  async function load() {
    try {
      const [d, ev, i, c] = await Promise.all([
        api.devices('rtl_433'),
        api.events(50, 'rtl_433'),
        api.rtl433(),
        api.cars().catch(() => null),
      ]);
      devices = d;
      info = i;
      cars = c?.cars ?? [];
      const byId = new Map(d.map((x) => [x.id, x]));
      feed = ev.flatMap((event) => {
        const device = byId.get(event.device_id);
        return device ? [{ device, event }] : [];
      });
    } catch (e) {
      fail(e);
    }
  }

  async function refreshStatus() {
    if (denied) return;
    try {
      info = await api.rtl433();
    } catch {
      /* keep the last status */
    }
  }

  onMount(() => {
    load();
    const t = setInterval(() => {
      now = Date.now();
      refreshStatus();
    }, 5000);
    return () => clearInterval(t);
  });

  /** Open a device's details (used by the dashboard). */
  export async function open(id: number) {
    let d = devices.find((x) => x.id === id);
    if (!d) {
      try {
        d = (await api.devices('rtl_433')).find((x) => x.id === id);
      } catch (e) {
        fail(e);
      }
    }
    if (d && selectedId !== id) await select(d);
  }

  async function copyId(id: string) {
    try {
      await navigator.clipboard.writeText(id);
      copied = true;
      setTimeout(() => (copied = false), 1500);
    } catch {
      /* clipboard blocked; the ID is still selectable */
    }
  }

  async function select(d: Device) {
    if (selectedId === d.id) {
      selectedId = null;
      return;
    }
    selectedId = d.id;
    copied = false;
    nameInput = d.name ?? '';
    burstArmed = false;
    api
      .burstLog(d.id)
      .then((r) => {
        if (selectedId === d.id) burstArmed = r.armed;
      })
      .catch(() => {});
    await loadHistory();
  }

  /** Bumped on every reload so answers for an old device or range are dropped. */
  let loadSeq = 0;

  /** Reload the charts and the first page of the history for the current range. */
  async function loadHistory() {
    const id = selectedId;
    if (id === null) return;
    const seq = ++loadSeq;
    now = Date.now();
    const w = win;
    history = [];
    histMore = true;
    chartEvents = [];
    averaged = null;
    inspectId = null;
    chartsLoading = true;
    const until = w.live ? undefined : w.to;
    const charts =
      w.to - w.from > RAW_MAX
        ? api.deviceSeries(id, { since: w.from, until, fields: CHART_KEYS, buckets: 600 }).then((s) => {
            if (seq === loadSeq) averaged = s;
          })
        : api
            .deviceEvents(id, { since: w.from, before: until, limit: 10_000 })
            .then((h) => {
              if (seq === loadSeq) chartEvents = h;
            });
    try {
      await Promise.all([charts, loadMore(seq)]);
    } catch (e) {
      fail(e);
    } finally {
      if (seq === loadSeq) chartsLoading = false;
    }
  }

  /** The next page of the history (endless scroll). */
  async function loadMore(seq = loadSeq) {
    const id = selectedId;
    if (id === null || histLoading || !histMore) return;
    histLoading = true;
    const last = history.at(-1);
    try {
      const page = await api.deviceEvents(id, {
        since: win.from,
        before: last ? last.ts : win.live ? undefined : win.to,
        beforeId: last?.id,
        limit: HISTORY_PAGE,
      });
      if (seq !== loadSeq) return;
      const seen = new Set(history.map((e) => e.id));
      history = [...history, ...page.filter((e) => !seen.has(e.id))];
      histMore = page.length === HISTORY_PAGE;
    } catch (e) {
      if (seq === loadSeq) histMore = false;
      fail(e);
    } finally {
      histLoading = false;
    }
  }

  async function armBurst(on: boolean) {
    const id = selectedId;
    if (id === null) return;
    try {
      const r = await api.setBurstLog(id, on);
      if (selectedId === id) burstArmed = r.armed;
    } catch (e) {
      fail(e);
    }
  }

  async function setRecordAll(on: boolean) {
    try {
      await api.setRecordAllBursts(on);
      if (info) info = { ...info, record_all_bursts: on };
    } catch (e) {
      fail(e);
    }
  }

  function burstDeleted(eventId: number) {
    history = history.map((e) => (e.id === eventId ? { ...e, burst: false } : e));
  }

  function setRange(ms: number) {
    rangeMs = ms;
    loadHistory();
  }

  /** Switch to picked dates, starting from the range shown now. */
  function pickDates() {
    if (rangeMs === null) return;
    customFrom = isoDay(new Date(win.from));
    customTo = today;
    rangeMs = null;
    loadHistory();
  }

  function setDates() {
    if (!customFrom || !customTo) return;
    // Keep within what's kept, and the right way round.
    if (customFrom < earliest) customFrom = earliest;
    if (customTo > today) customTo = today;
    if (customFrom > customTo) [customFrom, customTo] = [customTo, customFrom];
    loadHistory();
  }

  async function update(d: Device, patch: DevicePatch) {
    busy = true;
    err = null;
    try {
      const updated = await api.updateDevice(d.id, patch);
      const i = devices.findIndex((x) => x.id === d.id);
      if (i >= 0) devices[i] = updated;
    } catch (e) {
      fail(e);
    } finally {
      busy = false;
    }
  }

  /** Delete a sensor's stored readings, keeping the sensor itself. */
  async function clearHistory(d: Device) {
    const ok = await confirmAsk(
      `Clear the history of ${deviceLabel(d)}? Its ${d.count} stored readings are deleted; the sensor, its name and dashboard place stay. This cannot be undone.`,
      { ok: 'Clear history', danger: true },
    );
    if (!ok) return;
    busy = true;
    err = null;
    try {
      const updated = await api.clearHistory(d.id);
      const i = devices.findIndex((x) => x.id === d.id);
      if (i >= 0) devices[i] = updated;
      if (selectedId === d.id) await loadHistory();
    } catch (e) {
      fail(e);
    } finally {
      busy = false;
    }
  }

  async function remove(d: Device) {
    if (!(await confirmAsk(`Delete ${deviceLabel(d)} and its ${d.count} readings?`, { ok: 'Delete', danger: true }))) return;
    try {
      await api.deleteDevice(d.id);
      devices = devices.filter((x) => x.id !== d.id);
      feed = feed.filter((f) => f.device.id !== d.id);
      selectedId = null;
    } catch (e) {
      fail(e);
    }
  }

  async function tuneToIsm() {
    if (!info) return;
    try {
      // Sit 80 kHz above the target so the DC spike stays clear of it.
      await api.configure({ center_hz: info.config.frequency_hz + 80_000, sample_rate: 1_024_000 });
      setTimeout(refreshStatus, 500);
    } catch (e) {
      fail(e);
    }
  }

  function saveName(e: SubmitEvent) {
    e.preventDefault();
    if (selected) update(selected, { name: nameInput });
  }

  const time = (ms: number) => new Date(ms).toLocaleTimeString();
  /** History rows span days to years: add the date to anything not from today. */
  const histTime = (ms: number) =>
    new Date(ms).toDateString() === new Date(now).toDateString()
      ? time(ms)
      : new Date(ms).toLocaleString(undefined, { dateStyle: 'short', timeStyle: 'medium' });
</script>

{#if denied}
  <section class="panel">
    <h2>Sensors</h2>
    <p class="muted">Sensor data (TPMS and other ISM devices) is only shown to admins on this server.</p>
  </section>
{:else}
  <div class="sensors">
    <section class="panel main">
      <div class="head">
        <h2>Sensors</h2>
        {#if info}
          {@const s = info.status}
          <div class="status small-text">
            <span class="dot" class:ok={s.running && s.in_band} class:bad={!!s.error}></span>
            {#if !s.enabled}
              <span>rtl_433 is turned off</span>
            {:else if unsupported(radio, s.frequency_hz)}
              <span class="na-tag">Disabled</span>
              <span>{formatMHz(s.frequency_hz, 3)}: {unsupported(radio, s.frequency_hz)}</span>
            {:else if s.error}
              <span class="error-text">{s.error}</span>
            {:else if !s.in_band}
              <span
                >Idle: {formatMHz(s.frequency_hz, 3)} is outside the tuned band{radio
                  ? ` (${formatMHz(radio.settings.center_hz, 3)})`
                  : ''}</span
              >
              {#if isAdmin && radio?.can_tune}
                <button type="button" class="small" onclick={tuneToIsm}>Tune to {formatMHz(s.frequency_hz, 2)}</button>
              {/if}
            {:else}
              <span>rtl_433 decoding {formatMHz(s.frequency_hz, 3)} at {formatRate(s.sample_rate)}</span>
            {/if}
            {#if info.mqtt}
              <span class="pill" title={info.mqtt.error ?? info.mqtt.server}>
                <span class="dot" class:ok={info.mqtt.connected} class:bad={!info.mqtt.connected}></span>
                MQTT
              </span>
            {/if}
            {#if isAdmin}
              <label
                class="pill rec-all"
                class:on={info.record_all_bursts}
                title="Save every sensor's radio burst (IQ and pulses) with its packet, once rtl_433 decodes the burst as that sensor. Saved bursts take space and go when their packets age out."
              >
                <input
                  type="checkbox"
                  checked={info.record_all_bursts}
                  onchange={(e) => setRecordAll(e.currentTarget.checked)}
                />
                Record all bursts
              </label>
            {:else if info.record_all_bursts}
              <span class="pill rec-all on">Recording all bursts</span>
            {/if}
          </div>
        {/if}
      </div>

      <div class="filters">
        <input type="search" placeholder="Filter by name, model or ID" bind:value={query} aria-label="Filter devices" />
        <select bind:value={kind} aria-label="Device type">
          <option value="all">All types ({devices.length})</option>
          <option value="tpms">TPMS ({tpmsCount})</option>
          <option value="other">Other ({devices.length - tpmsCount})</option>
        </select>
        <label class="check"><input type="checkbox" bind:checked={trackedOnly} /> Tracked only</label>
      </div>

      {#if err}<p class="error">{err}</p>{/if}

      {#if isAdmin && sel.size > 0}
        <div class="bulk small-text" role="toolbar" aria-label="Selected devices">
          <strong>{sel.size} selected</strong>
          <button type="button" class="small danger" onclick={removeSelected}>Delete</button>
          <button type="button" class="small" onclick={() => sel.clear()}>Clear</button>
        </div>
      {/if}

      {#if devices.length === 0}
        <p class="muted empty">
          No devices heard yet. rtl_433 only runs while {info ? formatMHz(info.config.frequency_hz, 2) : '433.92 MHz'} is
          inside the tuned band.
        </p>
      {:else}
        <div class="table-wrap">
          <table>
            <thead>
              <tr>
                {#if isAdmin}
                  <th class="pick">
                    <input
                      type="checkbox"
                      aria-label="Select all shown devices"
                      checked={sel.allOf(order)}
                      use:indeterminate={sel.someOf(order) && !sel.allOf(order)}
                      onchange={() => sel.toggleAll(order)}
                    />
                  </th>
                {/if}
                <th aria-sort={ariaSort('name')}><button type="button" class="sort" onclick={() => sortBy('name')}>Device {arrow('name')}</button></th>
                <th>Readings</th>
                <th class="num hide-sm" aria-sort={ariaSort('signal')}
                  ><button type="button" class="sort" onclick={() => sortBy('signal')}>Signal {arrow('signal')}</button></th
                >
                <th aria-sort={ariaSort('seen')}><button type="button" class="sort" onclick={() => sortBy('seen')}>Last heard {arrow('seen')}</button></th>
                <th class="num hide-sm" aria-sort={ariaSort('count')}
                  ><button type="button" class="sort" onclick={() => sortBy('count')}>Count {arrow('count')}</button></th
                >
                <th title="Tracked devices are kept forever and published to Home Assistant">Track</th>
              </tr>
            </thead>
            <tbody>
              {#each sorted as d (d.id)}
                {@const r = d.last_data}
                <tr class:sel={d.id === selectedId} class:picked={sel.has(d.id)} onclick={() => select(d)}>
                  {#if isAdmin}
                    <td class="pick">
                      <input
                        type="checkbox"
                        checked={sel.has(d.id)}
                        aria-label="Select {deviceLabel(d)}"
                        onclick={(e) => {
                          // No preventDefault: the browser would undo the tick after
                          // this handler. Sync the box to the set instead (Shift+click
                          // can leave an already-picked row picked).
                          e.stopPropagation();
                          sel.toggle(d.id, e.shiftKey, order);
                          e.currentTarget.checked = sel.has(d.id);
                        }}
                      />
                    </td>
                  {/if}
                  <td>
                    <button type="button" class="link" onclick={(e) => { e.stopPropagation(); select(d); }}>
                      {deviceTitle(d)}
                    </button>
                    {#if d.dash_pos !== null}<span class="badge" title="On the dashboard">dashboard</span>{/if}
                    {#if cars.length > 0}
                      {@const fit = fittedTo(d, cars)}
                      {#if fit}
                        <span class="badge car" title="Tyre sensor: {fittedText(fit)}" data-testid="sensor-car"
                          >{fit.car.name}{fit.car.reg ? ` · ${fit.car.reg}` : ''} · {fit.wheel.label}</span
                        >
                      {/if}
                    {/if}
                    <div><DeviceIdent device={d} showModel={!!d.name} /></div>
                  </td>
                  <td class="readings">{readings(r).slice(0, 4).join(' · ')}</td>
                  <td class="num hide-sm">
                    {#if typeof r.rssi === 'number'}
                      {r.rssi.toFixed(1)} dB
                      <div class="dist muted" title={distTitle}>{dist(r.rssi)}</div>
                    {/if}
                  </td>
                  <td class="nowrap" title={new Date(d.last_seen).toLocaleString()}>{relTime(d.last_seen, now)}</td>
                  <td class="num hide-sm">{d.count}</td>
                  <td>
                    <input
                      type="checkbox"
                      checked={d.tracked}
                      disabled={!isAdmin || busy}
                      aria-label="Track {deviceLabel(d)}"
                      onclick={(e) => e.stopPropagation()}
                      onchange={(e) => update(d, { tracked: (e.currentTarget as HTMLInputElement).checked })}
                    />
                  </td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      {/if}
    </section>

    <aside class="side">
      {#if selected}
        <section class="panel">
          <div class="head">
            <h2>{deviceTitle(selected)}</h2>
            <button type="button" class="small" onclick={() => (selectedId = null)}>Close</button>
          </div>
          <dl class="small-text">
            <dt>Model</dt>
            <dd class="model">
              <span>{selected.model}</span>
              {#if selected.dev_id}
                <span class="id">
                  ID <code>{selected.dev_id}</code>
                  {#if canCopy}
                    <button type="button" class="small" onclick={() => copyId(selected!.dev_id!)}
                      >{copied ? 'Copied' : 'Copy'}</button
                    >
                  {/if}
                </span>
              {/if}
            </dd>
            {#if selected.channel}<dt>Channel</dt><dd>{selected.channel}</dd>{/if}
            {#if selected.kind}<dt>Type</dt><dd>{selected.kind}</dd>{/if}
            {#if selFitted}<dt>Fitted to</dt><dd data-testid="sensor-fitted">{fittedText(selFitted)}</dd>{/if}
            <dt>First heard</dt><dd>{new Date(selected.first_seen).toLocaleString()}</dd>
            <dt>Readings</dt><dd>{selected.count}</dd>
            {#if selRssi !== null}
              <dt>Distance</dt>
              <dd title={distTitle}>
                {dist(selRssi)}
                <span class="muted">(estimate from median signal {selRssi.toFixed(1)} dB{agc ? ', AGC on' : ''})</span>
              </dd>
            {/if}
          </dl>
          {#if isAdmin && selRssi !== null}
            <details class="calib small-text">
              <summary>Calibrate distance</summary>
              <form onsubmit={calibrate}>
                <label>
                  This sensor is
                  <input type="number" min="0.1" step="any" placeholder="e.g. 5" bind:value={calInput} aria-label="Known distance in metres" />
                  m away
                </label>
                <label>
                  Path loss exponent
                  <input type="number" min="1" max="6" step="0.1" bind:value={expInput} aria-label="Path loss exponent" />
                </label>
                <button type="submit" class="small">Save</button>
              </form>
              <p class="muted">
                Sets the level expected at 1 m (now {model.ref_db} dB) for all sensors, from this one's median signal.
                Exponent: 2 in open air, about 3 through walls. Leave the distance empty to change only the exponent.
              </p>
              {#if calMsg}<p>{calMsg}</p>{/if}
            </details>
          {/if}
          {#if isAdmin}
            <form class="name" onsubmit={saveName}>
              <input placeholder="Name, e.g. Garden sensor" maxlength="64" bind:value={nameInput} aria-label="Device name" />
              <button type="submit" disabled={busy}>Save</button>
            </form>
            <div class="actions">
              <label class="check">
                <input
                  type="checkbox"
                  checked={selected.tracked}
                  disabled={busy}
                  onchange={(e) => update(selected!, { tracked: (e.currentTarget as HTMLInputElement).checked })}
                />
                Track (keep, publish to Home Assistant)
              </label>
              <label class="check">
                <input
                  type="checkbox"
                  checked={selected.dash_pos !== null}
                  disabled={busy}
                  onchange={(e) => update(selected!, { dashboard: (e.currentTarget as HTMLInputElement).checked })}
                />
                Show on dashboard
              </label>
              <button
                type="button"
                class="small"
                disabled={busy}
                title="Show the high and low on the dashboard from now on"
                onclick={() => update(selected!, { reset_range: true })}>Reset high/low</button
              >
              <button type="button" class="small danger" disabled={busy || selected.count === 0}
                onclick={() => clearHistory(selected!)}>Clear history</button
              >
              <button type="button" class="small danger" onclick={() => remove(selected!)}>Delete</button>
            </div>
          {/if}
          <div class="range" role="group" aria-label="Time range">
            {#each RANGES as r (r.ms)}
              <button type="button" class="small" class:active={rangeMs === r.ms} onclick={() => setRange(r.ms)}
                >{r.label}</button
              >
            {/each}
            <button type="button" class="small" class:active={rangeMs === null} onclick={pickDates}>Dates…</button>
          </div>
          {#if rangeMs === null}
            <div class="dates">
              <label
                >From <input
                  type="date"
                  bind:value={customFrom}
                  min={earliest}
                  max={customTo || today}
                  onchange={setDates}
                /></label
              >
              <label
                >To <input type="date" bind:value={customTo} min={customFrom || earliest} max={today} onchange={setDates} /></label
              >
            </div>
          {/if}
          {#if averaged && charts.length > 0}
            <p class="muted small-text">Each point is the average over {stepText(averaged.step_ms)}.</p>
          {/if}
          {#each charts as c (c.key)}
            <TimeChart title={c.label} unit={c.unit} digits={c.digits} points={c.points} from={win.from} to={win.to} />
          {:else}
            <p class="muted small-text">
              {chartsLoading ? 'Loading readings…' : 'No numeric readings to chart in this period.'}
            </p>
          {/each}
          <div class="hist-head">
            <h3>History</h3>
            <span class="muted small-text"
              >{history.length}{histMore ? '+' : ''} packet{history.length === 1 ? '' : 's'}</span
            >
            <a class="small-button" href={csvHref} download title="Every packet in this range, oldest first"
              >Export CSV</a
            >
          </div>
          <div class="history">
            <table>
              <tbody>
                {#each history as ev (ev.id)}
                  <tr
                    class:inspect={inspectId === ev.id}
                    title="Show this packet in Packet debug"
                    onclick={() => (inspectId = inspectId === ev.id ? null : ev.id)}
                  >
                    <td class="nowrap muted" title={new Date(ev.ts).toLocaleString()}>{histTime(ev.ts)}</td>
                    <td>
                      {readings(ev.data).join(' · ')}
                      {#if ev.burst}<span class="iq" title="Radio burst saved with this packet">IQ</span>{/if}
                    </td>
                  </tr>
                {/each}
              </tbody>
            </table>
            {#if histMore}
              <div class="more muted small-text" use:nearEnd={() => loadMore()}>
                {histLoading ? 'Loading…' : ''}
              </div>
            {:else if history.length > 0}
              <p class="more muted small-text">Start of this range</p>
            {:else if !histLoading}
              <p class="more muted small-text">No packets in this range.</p>
            {/if}
          </div>
          <PacketDebug
            event={inspected}
            latest={inspectId === null || inspected?.id !== inspectId}
            deviceId={selected.id}
            {isAdmin}
            armed={burstArmed}
            recordAll={info?.record_all_bursts ?? false}
            onArm={armBurst}
            onBurstDeleted={burstDeleted}
          />
        </section>
      {:else}
        <section class="panel">
          <h2>Live</h2>
          {#if feed.length === 0}
            <p class="muted small-text">Decoded transmissions appear here as they arrive.</p>
          {/if}
          <ul class="feed">
            {#each feed as f (f.event.id)}
              <li>
                <span class="muted nowrap">{time(f.event.ts)}</span>
                <button type="button" class="link" onclick={() => select(f.device)}>{deviceTitle(f.device)}</button>
                <DeviceIdent device={f.device} showModel={!!f.device.name} />
                <div class="small-text">{readings(f.event.data).slice(0, 3).join(' · ')}</div>
              </li>
            {/each}
          </ul>
        </section>
      {/if}
    </aside>
  </div>
{/if}

<style>
  .sensors {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 420px;
    gap: 16px;
    align-items: start;
  }
  .main {
    min-width: 0;
  }
  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    justify-content: space-between;
    gap: 6px 12px;
  }
  .status {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }
  .error-text {
    color: var(--bad);
  }
  .pill {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 2px 9px;
    border: 1px solid var(--border);
    border-radius: 999px;
  }
  .rec-all {
    cursor: pointer;
  }
  .rec-all input {
    margin: 0;
  }
  .rec-all.on {
    border-color: var(--warn);
    color: var(--warn);
  }
  .filters {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin: 4px 0 10px;
  }
  .filters input[type='search'] {
    flex: 1 1 200px;
    min-width: 0;
  }
  .check {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: 14px;
  }
  .empty {
    margin: 24px 0;
  }
  .bulk {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    padding: 6px 10px;
    margin: 0 0 8px;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--surface-2);
  }
  th.pick,
  td.pick {
    width: 1%;
    padding-right: 0;
  }
  tbody tr.picked,
  tbody tr.picked:hover {
    background: color-mix(in srgb, var(--accent) 18%, transparent);
  }
  tr.picked td:first-child {
    box-shadow: inset 3px 0 0 var(--accent);
  }
  button.sort {
    background: none;
    border: none;
    padding: 0;
    color: inherit;
    font: inherit;
    white-space: nowrap;
  }
  button.sort:hover {
    color: var(--text);
  }
  .table-wrap {
    overflow-x: auto;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: 14px;
  }
  th,
  td {
    text-align: left;
    padding: 6px 8px;
    border-bottom: 1px solid var(--border);
    vertical-align: top;
  }
  th {
    color: var(--muted);
    font-weight: 500;
    white-space: nowrap;
  }
  tbody tr {
    cursor: pointer;
  }
  tbody tr:hover,
  tr.sel {
    background: var(--surface-2);
  }
  .num {
    text-align: right;
    font-variant-numeric: tabular-nums;
  }
  .nowrap {
    white-space: nowrap;
  }
  .readings {
    font-variant-numeric: tabular-nums;
  }
  button.link {
    background: none;
    border: none;
    padding: 0;
    color: var(--accent);
    font-weight: 500;
    text-align: left;
  }
  .side {
    display: grid;
    gap: 16px;
    min-width: 0;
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
  .model {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 12px;
  }
  .model .id {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    color: var(--muted);
  }
  .model code {
    font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
    color: var(--text);
    background: var(--surface-2);
    border: 1px solid var(--border);
    border-radius: 4px;
    padding: 0 5px;
    user-select: all;
  }
  .badge {
    margin-left: 6px;
    padding: 0 6px;
    border: 1px solid var(--border);
    border-radius: 999px;
    color: var(--muted);
    font-size: 11px;
  }
  .badge.car {
    color: var(--text);
    border-color: var(--accent);
    white-space: nowrap;
  }
  dd {
    margin: 0;
    overflow-wrap: anywhere;
  }
  .dist {
    font-size: 12px;
    cursor: help;
  }
  .calib {
    margin: 0 0 12px;
  }
  .calib summary {
    cursor: pointer;
    color: var(--muted);
  }
  .calib form {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px 12px;
    margin: 6px 0;
  }
  .calib input {
    width: 5.5em;
  }
  .calib p {
    margin: 4px 0;
  }
  .name {
    display: flex;
    gap: 8px;
  }
  .name input {
    flex: 1;
    min-width: 0;
  }
  .actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    margin: 10px 0 0;
  }
  .range {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    margin: 14px 0 10px;
  }
  .dates {
    display: flex;
    flex-wrap: wrap;
    gap: 6px 14px;
    margin: 0 0 10px;
    font-size: 13px;
  }
  .dates input {
    margin-left: 4px;
  }
  .hist-head {
    display: flex;
    align-items: baseline;
    gap: 10px;
    margin: 16px 0 6px;
  }
  .hist-head h3 {
    margin: 0;
  }
  .small-button {
    margin-left: auto;
    padding: 4px 10px;
    font-size: 13px;
    border: 1px solid var(--border);
    border-radius: 6px;
    color: inherit;
    text-decoration: none;
    white-space: nowrap;
  }
  .small-button:hover {
    border-color: var(--accent);
  }
  .more {
    min-height: 1px;
    margin: 6px 0;
    text-align: center;
  }
  .range .active {
    background: var(--accent);
    color: var(--accent-text);
    border-color: var(--accent);
  }
  h3 {
    margin: 16px 0 6px;
    font-size: 15px;
  }
  .history {
    max-height: 420px;
    overflow-y: auto;
  }
  .history td {
    font-size: 13px;
    cursor: pointer;
  }
  .iq {
    margin-left: 6px;
    font-size: 10px;
    padding: 0 5px;
    border-radius: 999px;
    background: color-mix(in srgb, var(--ok) 25%, transparent);
    color: var(--ok);
  }
  .history tr.inspect td {
    background: color-mix(in srgb, var(--accent) 18%, transparent);
  }
  .feed {
    list-style: none;
    margin: 0;
    padding: 0;
    max-height: 640px;
    overflow-y: auto;
  }
  .feed li {
    padding: 6px 0;
    border-bottom: 1px solid var(--border);
    font-size: 14px;
  }
  .feed .link {
    margin-left: 6px;
  }
  .feed .small-text {
    overflow-wrap: anywhere;
  }
  @media (max-width: 1000px) {
    .sensors {
      grid-template-columns: minmax(0, 1fr);
    }
  }
  @media (max-width: 560px) {
    .hide-sm {
      display: none;
    }
  }
</style>
