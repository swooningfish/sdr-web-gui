<script lang="ts">
  import { api, type Car, type Device, type Tyre, type VehicleKind, type Wheel } from '../lib/api';
  import { relTime } from '../lib/format';
  import {
    VEHICLE_COLOURS,
    VEHICLE_KINDS,
    WHEELS,
    colourFromName,
    entryValue,
    formatPressure,
    readingKpa,
    toKpa,
    unitInfo,
    vehicleKind,
    type PressureUnit,
  } from '../lib/tpms';
  import SensorPicker, { type PickerOption } from './SensorPicker.svelte';

  let {
    car,
    others,
    devices,
    unit,
    now,
    busy,
    onsave,
    oncancel,
    ondelete,
  }: {
    /** The vehicle being edited (id 0 = new). */
    car: Car;
    /** The other vehicles, to show which sensors are taken. */
    others: Car[];
    /** TPMS sensors heard by rtl_433, most recent first. */
    devices: Device[];
    unit: PressureUnit;
    now: number;
    busy: boolean;
    onsave: (c: Car) => void;
    oncancel: () => void;
    ondelete: (() => void) | null;
  } = $props();

  type Row = { sensor: string; model: string; kpa: number | null; manual: boolean };

  const u = $derived(unitInfo(unit));
  // Form state, in the display unit; seeded once from the car.
  let name = $state('');
  let reg = $state('');
  let kind = $state<VehicleKind>('car');
  let colour = $state<string | null>(null);
  /** Registration lookup (DVLA): offered only when the server has a key. */
  let canLookup = $state(false);
  let looking = $state(false);
  let lookupMsg = $state<string | null>(null);
  let lookupErr = $state(false);
  let front = $state<number | null>(null);
  let rear = $state<number | null>(null);
  let rows = $state<Record<Wheel, Row>>({} as Record<Wheel, Row>);
  let err = $state<string | null>(null);
  let seeded = false;

  $effect.pre(() => {
    if (seeded) return;
    seeded = true;
    name = car.name;
    reg = car.reg;
    kind = vehicleKind(car);
    colour = car.colour ?? null;
    front = car.id || car.front_kpa ? entryValue(car.front_kpa, unit) : null;
    rear = car.id || car.rear_kpa ? entryValue(car.rear_kpa, unit) : null;
    rows = Object.fromEntries(
      WHEELS.map((w) => {
        const t = car.tyres[w.id];
        return [
          w.id,
          {
            sensor: t?.sensor ?? '',
            model: t?.model ?? '',
            kpa: t?.kpa ? entryValue(t.kpa, unit) : null,
            manual: !!t?.sensor && !heard(t.sensor, t.model ?? ''),
          },
        ];
      }),
    ) as Record<Wheel, Row>;
  });

  $effect(() => {
    api
      .vehicleLookupEnabled()
      .then((r) => (canLookup = r.enabled))
      .catch(() => (canLookup = false));
  });

  async function lookup() {
    if (!reg.trim()) return;
    looking = true;
    lookupMsg = null;
    lookupErr = false;
    try {
      const v = await api.lookupVehicle(reg);
      const hex = colourFromName(v.colour);
      if (hex) colour = hex;
      if (!name.trim() && v.make) name = titleCase(v.make);
      const what = [v.year, v.make && titleCase(v.make), v.colour && v.colour.toLowerCase(), v.fuel?.toLowerCase()]
        .filter(Boolean)
        .join(' · ');
      lookupMsg = `DVLA: ${what || 'found, no details'}${v.colour && !hex ? ' (colour not in the list, pick one)' : ''}`;
    } catch (e) {
      lookupErr = true;
      lookupMsg = e instanceof Error ? e.message : String(e);
    } finally {
      looking = false;
    }
  }

  function titleCase(s: string): string {
    return s.toLowerCase().replace(/\b[a-z]/g, (c) => c.toUpperCase());
  }

  /** Where else a sensor is fitted: "Van · RL", or "FR" on this car. */
  function takenBy(id: string, wheel: Wheel): string | null {
    const key = id.toLowerCase();
    for (const w of WHEELS) {
      if (w.id !== wheel && rows[w.id]?.sensor.toLowerCase() === key) return w.label;
    }
    for (const c of others) {
      for (const w of WHEELS) {
        if (c.tyres[w.id]?.sensor?.toLowerCase() === key) return `${c.name} · ${w.label}`;
      }
    }
    return null;
  }

  function optionLabel(d: Device): string {
    const kpa = readingKpa(d.last_data);
    return [d.name ?? d.model, d.dev_id, kpa !== null ? `${formatPressure(kpa, unit)} ${u.label}` : null, relTime(d.last_seen, now)]
      .filter(Boolean)
      .join(' · ');
  }

  /** The picker's choices for one tyre: none, each heard sensor, enter an ID. */
  function choices(wheel: Wheel): PickerOption[] {
    return [
      { value: '', label: 'No sensor' },
      ...devices.map((d) => ({
        value: String(d.id),
        label: optionLabel(d),
        note: d.dev_id ? takenBy(d.dev_id, wheel) : null,
      })),
      { value: 'manual', label: 'Enter an ID…' },
    ];
  }

  function heard(sensor: string, model: string): Device | undefined {
    const id = sensor.toLowerCase();
    return devices.find((d) => d.dev_id?.toLowerCase() === id && (!model || d.model === model));
  }

  /** The picker's value for a row: the matching heard device, else manual. */
  function picked(r: Row): string {
    if (r.manual) return 'manual';
    if (!r.sensor) return '';
    const d = heard(r.sensor, r.model);
    return d ? String(d.id) : 'manual';
  }

  function pick(wheel: Wheel, value: string) {
    const r = rows[wheel];
    r.manual = value === 'manual';
    if (value === '') {
      r.sensor = '';
      r.model = '';
    } else if (value === 'manual') {
      r.model = '';
    } else {
      const d = devices.find((d) => String(d.id) === value);
      if (!d?.dev_id) return;
      r.sensor = d.dev_id.toLowerCase();
      r.model = d.model;
    }
    // One sensor, one tyre: taking it from another tyre of this car clears that one.
    if (r.sensor) {
      for (const w of WHEELS) {
        if (w.id !== wheel && rows[w.id].sensor.toLowerCase() === r.sensor.toLowerCase()) {
          rows[w.id].sensor = '';
          rows[w.id].model = '';
          rows[w.id].manual = false;
        }
      }
    }
  }

  function save(e: SubmitEvent) {
    e.preventDefault();
    err = null;
    if (!name.trim()) return void (err = 'Give the vehicle a name.');
    if (!front || !rear || front <= 0 || rear <= 0)
      return void (err = `Enter the recommended front and rear pressures (${u.label}).`);
    const seen = new Set<string>();
    const tyres: Partial<Record<Wheel, Tyre>> = {};
    for (const w of WHEELS) {
      const r = rows[w.id];
      const sensor = r.sensor.trim().toLowerCase();
      if (sensor && !/^[a-z0-9_-]{1,24}$/.test(sensor))
        return void (err = `${w.long}: a sensor ID is up to 24 letters or digits (as rtl_433 shows it).`);
      if (sensor && seen.has(sensor)) return void (err = `Sensor ${sensor} is on two tyres.`);
      if (sensor) seen.add(sensor);
      const kpa = r.kpa && r.kpa > 0 ? toKpa(r.kpa, unit) : null;
      if (sensor || kpa) tyres[w.id] = { sensor: sensor || null, model: sensor && r.model ? r.model : null, kpa };
    }
    onsave({
      id: car.id,
      name: name.trim(),
      kind,
      colour,
      reg: reg.trim().toUpperCase(),
      front_kpa: toKpa(front, unit),
      rear_kpa: toKpa(rear, unit),
      tyres,
    });
  }
</script>

<form class="panel editor" onsubmit={save} data-testid="car-editor">
  <h3>{car.id ? `Edit ${car.name}` : 'Add a vehicle'}</h3>
  <div class="fields">
    <label>Name <input bind:value={name} maxlength="40" placeholder="e.g. Fiesta" required /></label>
    <label
      >Type
      <select bind:value={kind}>
        {#each VEHICLE_KINDS as k (k.id)}<option value={k.id}>{k.label}</option>{/each}
      </select></label
    >
    <label
      >Registration
      <span class="reg-row">
        <input bind:value={reg} maxlength="12" placeholder="e.g. AB12 CDE" autocapitalize="characters" />
        {#if canLookup}
          <button type="button" class="small" disabled={looking || !reg.trim()} onclick={lookup}
            title="Fill in the colour (and name, if empty) from the DVLA">{looking ? 'Looking…' : 'Look up'}</button
          >
        {/if}
      </span></label
    >
    <label
      >Front ({u.label})
      <input type="number" bind:value={front} min="0" step={u.step} inputmode="decimal" required /></label
    >
    <label
      >Rear ({u.label})
      <input type="number" bind:value={rear} min="0" step={u.step} inputmode="decimal" required /></label
    >
  </div>
  {#if lookupMsg}<p class="small-text hint" class:error={lookupErr} data-testid="lookup-msg">{lookupMsg}</p>{/if}
  <fieldset class="colours">
    <legend>Colour</legend>
    <button type="button" class="swatch none" class:on={!colour} aria-pressed={!colour} title="No colour"
      onclick={() => (colour = null)}>–</button
    >
    {#each VEHICLE_COLOURS as c (c.hex)}
      <button
        type="button"
        class="swatch"
        class:on={colour === c.hex}
        aria-pressed={colour === c.hex}
        title={c.name}
        aria-label={c.name}
        style:background={c.hex}
        onclick={() => (colour = c.hex)}
      ></button>
    {/each}
    <label class="custom" title="Another colour">
      <input type="color" value={colour ?? '#888888'} oninput={(e) => (colour = e.currentTarget.value)} aria-label="Another colour" />
    </label>
  </fieldset>
  <p class="muted small-text hint">
    Recommended pressures are on the sticker inside the driver's door pillar or fuel flap, or in the handbook (use the
    normal-load figures).
  </p>

  <table class="tyres">
    <thead>
      <tr><th>Tyre</th><th>Sensor</th><th>Own pressure ({u.label})</th></tr>
    </thead>
    <tbody>
      {#each WHEELS as w (w.id)}
        {@const r = rows[w.id]}
        {#if r}
          {@const sel = picked(r)}
          {@const taken = r.sensor ? takenBy(r.sensor, w.id) : null}
          <tr>
            <th scope="row">{w.long}</th>
            <td class="sensor">
              <SensorPicker
                options={choices(w.id)}
                value={sel}
                label="{w.long} sensor"
                onpick={(v) => pick(w.id, v)}
              />
              {#if sel === 'manual'}
                <input
                  bind:value={r.sensor}
                  oninput={() => (r.model = '')}
                  placeholder="ID, e.g. 5b1d0a03"
                  aria-label="{w.long} sensor ID"
                  maxlength="24"
                  spellcheck="false"
                  autocomplete="off"
                />
              {/if}
              {#if taken && !taken.includes('·')}
                <span class="note small-text">Also picked for {taken}</span>
              {:else if taken}
                <span class="note small-text">Moves from {taken}</span>
              {/if}
            </td>
            <td>
              <input
                type="number"
                class="own"
                bind:value={r.kpa}
                min="0"
                step={u.step}
                inputmode="decimal"
                placeholder={w.id === 'fl' || w.id === 'fr' ? 'front' : 'rear'}
                aria-label="{w.long} own recommended pressure"
              />
            </td>
          </tr>
        {/if}
      {/each}
    </tbody>
  </table>
  {#if devices.length === 0}
    <p class="muted small-text">
      No tyre sensors heard yet. Drive the vehicle past (or let it sit nearby) while the receiver is on 433.92 MHz, or enter
      the IDs printed on the sensors.
    </p>
  {/if}

  {#if err}<p class="error">{err}</p>{/if}
  <div class="actions">
    <button type="submit" class="primary" disabled={busy}>Save</button>
    <button type="button" onclick={oncancel} disabled={busy}>Cancel</button>
    {#if ondelete}
      <button type="button" class="danger" onclick={ondelete} disabled={busy}>Delete vehicle</button>
    {/if}
  </div>
</form>

<style>
  .editor {
    display: grid;
    gap: 10px;
    min-width: 0;
    /* In the vehicles grid, take a whole row so the sensor labels have room. */
    grid-column: 1 / -1;
    width: 100%;
    max-width: 52rem;
  }
  h3 {
    margin: 0;
  }
  .fields {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(100%, 160px), 1fr));
    gap: 8px 12px;
  }
  label {
    display: grid;
    gap: 4px;
    font-size: 13px;
    color: var(--muted);
  }
  label input {
    width: 100%;
  }
  .hint {
    margin: 0;
  }
  label select {
    width: 100%;
  }
  .reg-row {
    display: flex;
    gap: 6px;
  }
  .reg-row input {
    flex: 1;
    min-width: 0;
  }
  .colours {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    border: 0;
    padding: 0;
    margin: 0;
  }
  .colours legend {
    font-size: 13px;
    color: var(--muted);
    padding: 0;
    margin-bottom: 4px;
  }
  .swatch {
    width: 26px;
    height: 26px;
    padding: 0;
    border-radius: 50%;
    border: 2px solid var(--border);
    box-shadow: inset 0 0 0 1px #0003;
  }
  .swatch.none {
    background: var(--surface-2);
    color: var(--muted);
    font-size: 13px;
    line-height: 1;
  }
  .swatch.on {
    border-color: var(--accent);
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }
  .custom {
    display: inline-flex;
  }
  .custom input {
    width: 32px;
    height: 28px;
    padding: 0;
    border: 0;
    background: none;
  }
  .tyres {
    width: 100%;
    border-collapse: collapse;
  }
  .tyres th,
  .tyres td {
    text-align: left;
    padding: 5px 6px 5px 0;
    vertical-align: top;
    font-size: 14px;
  }
  .tyres thead th {
    color: var(--muted);
    font-weight: 500;
    font-size: 12px;
  }
  .tyres tbody th {
    font-weight: 500;
    white-space: nowrap;
    padding-top: 12px;
  }
  .sensor {
    display: grid;
    gap: 4px;
    width: 100%;
  }
  .sensor input {
    width: 100%;
    min-width: 0;
  }
  .own {
    width: 7em;
  }
  .note {
    color: var(--warn);
  }
  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }
  .actions .danger {
    margin-left: auto;
  }
  @media (max-width: 560px) {
    .tyres thead {
      display: none;
    }
    .tyres tr {
      display: grid;
      grid-template-columns: 1fr auto;
      grid-template-areas: 'name own' 'sensor sensor';
      border-top: 1px solid var(--border);
      padding: 4px 0;
    }
    .tyres tbody th {
      grid-area: name;
    }
    .tyres td.sensor {
      grid-area: sensor;
    }
    .tyres td:last-child {
      grid-area: own;
    }
  }
</style>
