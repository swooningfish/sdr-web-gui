<script lang="ts" module>
  export type PickerOption = {
    /** '' for no sensor, 'manual' for enter-an-ID, else the device id. */
    value: string;
    label: string;
    /** Extra text that is searched but shown dimmed, e.g. "on Van · RL". */
    note?: string | null;
  };
</script>

<script lang="ts">
  /**
   * A dropdown with a search box: type part of a sensor ID or make to narrow
   * the list. The list may be wider than the button, so long labels fit.
   */
  import { tick } from 'svelte';

  let {
    options,
    value,
    label,
    onpick,
  }: { options: PickerOption[]; value: string; label: string; onpick: (value: string) => void } = $props();

  const uid = `sp-${Math.random().toString(36).slice(2, 9)}`;
  let open = $state(false);
  let query = $state('');
  let active = $state(0);
  let shift = $state(0);
  let root: HTMLDivElement;
  let trigger: HTMLButtonElement;
  let search = $state<HTMLInputElement>();
  let panel = $state<HTMLDivElement>();

  const current = $derived(options.find((o) => o.value === value) ?? options[0]);
  const text = (o: PickerOption) => (o.note ? `${o.label} (${o.note})` : o.label);
  const shown = $derived.by(() => {
    const terms = query.toLowerCase().split(/\s+/).filter(Boolean);
    if (!terms.length) return options;
    return options.filter((o) => {
      const hay = text(o).toLowerCase();
      return terms.every((t) => hay.includes(t));
    });
  });

  async function show() {
    open = true;
    query = '';
    shift = 0;
    active = Math.max(0, options.findIndex((o) => o.value === value));
    await tick();
    search?.focus();
    // Keep the list on screen: slide it left if it would run off the right edge.
    if (panel) {
      const r = panel.getBoundingClientRect();
      const over = r.right - (document.documentElement.clientWidth - 8);
      if (over > 0) shift = -Math.min(over, r.left - 8);
    }
    scrollActive();
  }

  function close(refocus = true) {
    open = false;
    if (refocus) trigger?.focus();
  }

  function choose(o: PickerOption) {
    onpick(o.value);
    close();
  }

  async function scrollActive() {
    await tick();
    panel?.querySelector<HTMLElement>(`#${uid}-${active}`)?.scrollIntoView({ block: 'nearest' });
  }

  function onKey(e: KeyboardEvent) {
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      if (!shown.length) return;
      active = (active + (e.key === 'ArrowDown' ? 1 : -1) + shown.length) % shown.length;
      scrollActive();
    } else if (e.key === 'Enter') {
      e.preventDefault();
      if (shown[active]) choose(shown[active]);
    } else if (e.key === 'Escape') {
      e.preventDefault();
      close();
    } else if (e.key === 'Tab') {
      close(false);
    }
  }

  function onTriggerKey(e: KeyboardEvent) {
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      show();
    }
  }

  function onDocDown(e: PointerEvent) {
    if (open && !root.contains(e.target as Node)) close(false);
  }
</script>

<svelte:document onpointerdown={onDocDown} />

<div class="picker" bind:this={root}>
  <button
    type="button"
    class="trigger"
    bind:this={trigger}
    role="combobox"
    aria-label={label}
    aria-haspopup="listbox"
    aria-expanded={open}
    aria-controls="{uid}-list"
    title={current ? text(current) : ''}
    onclick={() => (open ? close() : show())}
    onkeydown={onTriggerKey}
  >
    <span class="cur">{current?.label ?? ''}</span>
    <span class="caret" aria-hidden="true">▾</span>
  </button>

  {#if open}
    <div class="panel-pop" bind:this={panel} style:transform="translateX({shift}px)">
      <input
        bind:this={search}
        bind:value={query}
        oninput={() => (active = 0)}
        onkeydown={onKey}
        type="search"
        placeholder="Search ID or make"
        aria-label="Search {label.toLowerCase()}s"
        aria-controls="{uid}-list"
        aria-activedescendant={shown[active] ? `${uid}-${active}` : undefined}
        autocomplete="off"
        spellcheck="false"
      />
      <ul id="{uid}-list" role="listbox" aria-label={label}>
        {#each shown as o, i (o.value)}
          <!-- svelte-ignore a11y_click_events_have_key_events (the search box drives the keys) -->
          <li
            id="{uid}-{i}"
            role="option"
            aria-selected={o.value === value}
            class:active={i === active}
            onpointerenter={() => (active = i)}
            onpointerdown={(e) => e.preventDefault()}
            onclick={() => choose(o)}
          >
            {o.label}{#if o.note}<span class="note">on {o.note}</span>{/if}
          </li>
        {:else}
          <li class="empty">No sensor matches “{query}”</li>
        {/each}
      </ul>
    </div>
  {/if}
</div>

<style>
  .picker {
    position: relative;
    min-width: 0;
  }
  .trigger {
    display: flex;
    align-items: center;
    gap: 6px;
    width: 100%;
    min-width: 0;
    text-align: left;
    font-weight: 400;
  }
  .cur {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .caret {
    color: var(--muted);
    font-size: 11px;
  }
  .panel-pop {
    position: absolute;
    top: calc(100% + 4px);
    left: 0;
    z-index: 20;
    min-width: 100%;
    width: max-content;
    max-width: min(34rem, calc(100vw - 16px));
    display: grid;
    gap: 6px;
    padding: 6px;
    background: var(--surface-2);
    border: 1px solid var(--border);
    border-radius: 8px;
    box-shadow: 0 8px 24px rgb(0 0 0 / 0.35);
  }
  .panel-pop input {
    width: 100%;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
    max-height: 16rem;
    overflow-y: auto;
  }
  li {
    padding: 6px 8px;
    border-radius: 5px;
    font-size: 14px;
    cursor: pointer;
    overflow-wrap: anywhere;
    font-variant-numeric: tabular-nums;
  }
  li.active {
    background: var(--surface);
  }
  li[aria-selected='true'] {
    color: var(--accent);
  }
  li.empty {
    color: var(--muted);
    cursor: default;
  }
  .note {
    color: var(--warn);
    margin-left: 0.5em;
  }
</style>
