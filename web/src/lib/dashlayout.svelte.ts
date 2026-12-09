// Dashboard card sizes, kept per browser: a wall screen and a phone want
// different layouts. A card's width is a number of grid columns; its height a
// minimum in pixels (0 = as tall as its content). Order stays on the server.

export type CardSize = { w: number; h: number };

const KEY = 'dash-card-sizes';
/** Height snaps to this many pixels. */
export const HEIGHT_STEP = 20;
export const MAX_SPAN = 4;
export const MAX_HEIGHT = 1200;

function load(): Record<string, CardSize> {
  try {
    const v = JSON.parse(localStorage.getItem(KEY) ?? '{}');
    return v && typeof v === 'object' ? v : {};
  } catch {
    return {};
  }
}

export const layout = $state<{ sizes: Record<string, CardSize> }>({ sizes: load() });

export function sizeOf(key: string): CardSize {
  return layout.sizes[key] ?? { w: 1, h: 0 };
}

export function setSize(key: string, s: CardSize, save = true) {
  const w = Math.max(1, Math.min(MAX_SPAN, Math.round(s.w)));
  const h = s.h <= 0 ? 0 : Math.min(MAX_HEIGHT, Math.round(s.h / HEIGHT_STEP) * HEIGHT_STEP);
  if (w === 1 && h === 0) delete layout.sizes[key];
  else layout.sizes[key] = { w, h };
  if (save) persist();
}

export function persist() {
  try {
    localStorage.setItem(KEY, JSON.stringify(layout.sizes));
  } catch {
    // Private mode or full: sizes last until the page is reloaded.
  }
}

/** Columns an auto-fill grid of `min`-px tracks has at this width. */
export function gridCols(width: number, min: number, gap: number): number {
  if (width <= 0) return 1;
  return Math.max(1, Math.floor((width + gap) / (Math.min(min, width) + gap)));
}

/** Inline style for a card: its span (never more than the grid has) and height. */
export function cardStyle(key: string, cols: number): string {
  const s = sizeOf(key);
  const span = Math.min(s.w, cols);
  return `grid-column: span ${span}; ${s.h ? `min-height: ${s.h}px;` : ''}`;
}
