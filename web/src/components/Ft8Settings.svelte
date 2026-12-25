<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type ExtraReceiver, type Ft8Info, type RadioState } from '../lib/api';
  import { unsupported } from '../lib/coverage';
  import { formatMHz } from '../lib/format';
  import ExtraReceiverRow from './ExtraReceiver.svelte';

  let { radio }: { radio: RadioState | null } = $props();

  let info = $state<Ft8Info | null>(null);
  let rx = $state<ExtraReceiver | null>(null);
  const source = $derived(info?.own_receiver ? info.receiver : radio);
  let enabled = $state(true);
  let on = $state<boolean[]>([]);
  let receiverHz = $state(14_074_000);
  let busy = $state(false);
  let err = $state<string | null>(null);
  let saved = $state(false);

  function fill(i: Ft8Info) {
    info = i;
    enabled = i.config.enabled;
    on = i.config.bands.map((b) => b.enabled);
    receiverHz = i.config.receiver_hz;
  }

  async function loadStatus() {
    const [i, r] = await Promise.all([api.ft8(), api.receivers()]);
    rx = r.receivers.find((x) => x.use === 'ft8') ?? null;
    if (info) info = { ...info, status: i.status, own_receiver: i.own_receiver, receiver: i.receiver };
  }

  onMount(() => {
    api.ft8().then(fill, (e) => (err = e instanceof Error ? e.message : String(e)));
    const poll = () => loadStatus().catch(() => {});
    poll();
    const t = setInterval(poll, 5000);
    return () => clearInterval(t);
  });

  async function save(e: SubmitEvent) {
    e.preventDefault();
    if (!info) return;
    err = null;
    saved = false;
    busy = true;
    try {
      const bands = info.config.bands.map((b, i) => ({ ...b, enabled: on[i] }));
      const r = await api.setFt8({ enabled, bands, receiver_hz: receiverHz });
      fill({ ...info, config: r.config });
      saved = true;
    } catch (e) {
      err = e instanceof Error ? e.message : String(e);
    } finally {
      busy = false;
    }
  }
</script>

<section class="panel">
  <h2>FT8 decoder</h2>
  {#if !info}
    <p class="muted">{err ?? 'Loading…'}</p>
  {:else}
    {#if rx}<ExtraReceiverRow {rx} heading="Receiver" onchange={loadStatus} />{/if}

    <form onsubmit={save}>
      <div class="own">
        <label for="ft8-own">Band for FT8's own receiver</label>
        <select id="ft8-own" bind:value={receiverHz}>
          {#each info.config.bands as b (b.frequency_hz)}
            <option value={b.frequency_hz}>{b.label} ({formatMHz(b.frequency_hz, 3)})</option>
          {/each}
        </select>
      </div>
      <h3>Bands</h3>
      <label class="check"><input type="checkbox" bind:checked={enabled} /> Decode FT8</label>
      <p class="muted small-text hint">
        Each band is decoded whenever its frequency is inside the tuned band. 20 m is busiest by day, 40 m and 80 m at night.
        Bands below 24 MHz need a receiver that covers HF and an antenna to suit.
      </p>
      <div class="bands">
        {#each info.config.bands as b, i (b.frequency_hz)}
          {@const why = unsupported(source, b.frequency_hz)}
          <label class="check" class:na-row={!!why} title={why ?? ''}>
            <input type="checkbox" bind:checked={on[i]} disabled={!enabled} />
            {b.label} <span class="muted small-text">{formatMHz(b.frequency_hz, 3)}</span>
          </label>
        {/each}
      </div>
      <div class="save"><button type="submit" class="primary" disabled={busy}>Save</button></div>
      {#if err}<p class="error">{err}</p>{/if}
      {#if saved}<p class="success" role="status">Saved</p>{/if}
    </form>

    <h3>Status</h3>
    {#if info.status.error}<p class="error small-text">{info.status.error}</p>{/if}
    {#each info.status.bands.filter((b) => b.in_band && b.enabled) as b (b.frequency_hz)}
      <p class="small-text"><span class="dot ok"></span> {b.label}: listening, {b.messages} messages since the start</p>
    {:else}
      <p class="muted small-text">Idle: no FT8 band is inside the tuned band.</p>
    {/each}
    {#if info.status.clock_offset !== null}
      <p class="muted small-text">Stations are {Math.abs(info.status.clock_offset).toFixed(1)} s from the server's clock.</p>
    {/if}
  {/if}
</section>

<style>
  .own {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 12px;
    margin-top: 8px;
    font-size: 14px;
  }
  .own label {
    color: var(--muted);
  }
  .check {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: 14px;
  }
  .bands {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(170px, 1fr));
    gap: 8px;
  }
  .save {
    margin-top: 12px;
  }
  h3 {
    margin: 18px 0 6px;
    font-size: 15px;
  }
</style>
