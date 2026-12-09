<script lang="ts">
  /**
   * The corner grip on a dashboard card in layout editing: drag to resize.
   * Width snaps to the grid's columns, height to 20 px steps; arrow keys do
   * the same a step at a time, and a double click (or Home) puts it back.
   * The card must be `position: relative` and a direct child of the grid.
   */
  import { HEIGHT_STEP, MAX_SPAN, persist, setSize, sizeOf } from '../lib/dashlayout.svelte';

  let { key, cols, label }: { key: string; cols: number; label: string } = $props();

  let btn: HTMLButtonElement;
  let dragging = $state(false);

  function geometry() {
    const card = btn.parentElement as HTMLElement;
    const grid = card.parentElement as HTMLElement;
    const gap = parseFloat(getComputedStyle(grid).columnGap) || 0;
    const colW = (grid.clientWidth - gap * (cols - 1)) / cols;
    return { card, gap, colW };
  }

  function down(e: PointerEvent) {
    if (e.button !== 0) return;
    e.preventDefault();
    const { card, gap, colW } = geometry();
    const rect = card.getBoundingClientRect();
    btn.setPointerCapture(e.pointerId);
    dragging = true;
    const move = (ev: PointerEvent) => {
      const w = Math.max(1, Math.min(cols, MAX_SPAN, Math.round((ev.clientX - rect.left + gap) / (colW + gap))));
      // A height below the content's has no effect: the card is never cut short.
      setSize(key, { w, h: ev.clientY - rect.top }, false);
    };
    const up = () => {
      dragging = false;
      btn.removeEventListener('pointermove', move);
      btn.removeEventListener('pointerup', up);
      btn.removeEventListener('pointercancel', up);
      persist();
    };
    btn.addEventListener('pointermove', move);
    btn.addEventListener('pointerup', up);
    btn.addEventListener('pointercancel', up);
  }

  function keydown(e: KeyboardEvent) {
    const s = sizeOf(key);
    const h = s.h || (btn.parentElement as HTMLElement).getBoundingClientRect().height;
    const step = e.shiftKey ? HEIGHT_STEP * 5 : HEIGHT_STEP;
    let next = { w: Math.min(s.w, cols), h: s.h };
    if (e.key === 'ArrowRight') next.w = Math.min(cols, MAX_SPAN, next.w + 1);
    else if (e.key === 'ArrowLeft') next.w = Math.max(1, next.w - 1);
    else if (e.key === 'ArrowDown') next.h = h + step;
    else if (e.key === 'ArrowUp') next.h = s.h ? s.h - step : 0;
    else if (e.key === 'Home') next = { w: 1, h: 0 };
    else return;
    e.preventDefault();
    setSize(key, next);
  }

  const size = $derived(sizeOf(key));
  const text = $derived(
    `${Math.min(size.w, cols)} of ${cols} column${cols === 1 ? '' : 's'}${size.h ? `, ${size.h} px tall` : ''}`,
  );
</script>

<button
  bind:this={btn}
  type="button"
  class="grip"
  class:dragging
  aria-label="Resize {label}: {text}. Arrow keys change it, Home resets"
  title="Drag to resize · double-click to reset"
  onpointerdown={down}
  onkeydown={keydown}
  ondblclick={() => setSize(key, { w: 1, h: 0 })}
>
  <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M11 3 L3 11 M11 7 L7 11 M11 11 Z" /></svg>
</button>
{#if dragging}<span class="readout small-text" aria-hidden="true">{text}</span>{/if}

<style>
  .grip {
    position: absolute;
    right: 2px;
    bottom: 2px;
    width: 26px;
    height: 26px;
    padding: 4px;
    border: 0;
    border-radius: 6px;
    background: color-mix(in srgb, var(--accent) 18%, transparent);
    color: var(--accent);
    cursor: nwse-resize;
    touch-action: none;
    z-index: 2;
  }
  .grip:hover,
  .grip.dragging,
  .grip:focus-visible {
    background: var(--accent);
    color: var(--accent-text);
  }
  svg {
    width: 100%;
    height: 100%;
    display: block;
  }
  path {
    stroke: currentColor;
    stroke-width: 1.6;
    stroke-linecap: round;
    fill: none;
  }
  .readout {
    position: absolute;
    right: 32px;
    bottom: 6px;
    padding: 2px 8px;
    border-radius: 6px;
    background: var(--surface-2);
    border: 1px solid var(--border);
    white-space: nowrap;
    z-index: 2;
  }
</style>
