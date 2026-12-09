<script lang="ts">
  /**
   * A vehicle seen from above, front at the top, for its dashboard card: the
   * outline of its type in its body colour, each road wheel coloured by its
   * tyre's warning level.
   */
  import type { VehicleKind } from '../lib/api';

  type Corner = 'fl' | 'fr' | 'rl' | 'rr';
  type Level = string;

  let {
    kind,
    colour = null,
    levels,
    label,
  }: { kind: VehicleKind; colour?: string | null; levels: Record<Corner, Level>; label: string } = $props();

  type Wheel = { w: Corner; x: number; y: number; width: number; height: number };
  type Shape = {
    wheels: Wheel[];
    shell: string;
    glass: string[];
    /** Roof panels, cab roof, a pickup's bed or a box body. */
    panels: { x: number; y: number; w: number; h: number; rx: number; cls?: string }[];
    /** Thin detail lines: roof rails, ribs, door seams. */
    lines: string;
    lamps: string;
    /** A spare wheel on the tailgate (SUV). */
    spare?: { cx: number; cy: number; r: number };
  };

  function axle(front: number, rear: number, x: [number, number], width: number, height: number, rearH = height): Wheel[] {
    return [
      { w: 'fl', x: x[0], y: front, width, height },
      { w: 'fr', x: x[1], y: front, width, height },
      { w: 'rl', x: x[0], y: rear, width, height: rearH },
      { w: 'rr', x: x[1], y: rear, width, height: rearH },
    ];
  }

  const ribs = (x1: number, x2: number, ys: number[]) => ys.map((y) => `M${x1} ${y} H${x2}`).join(' ');

  const SHAPES: Record<VehicleKind, Shape> = {
    car: {
      wheels: axle(34, 138, [6, 82], 12, 30),
      shell: 'M30 8 Q50 2 70 8 Q84 12 85 30 L86 170 Q86 192 66 195 Q50 197 34 195 Q14 192 14 170 L15 30 Q16 12 30 8 Z',
      glass: ['M24 62 Q50 50 76 62 L72 84 Q50 78 28 84 Z', 'M28 150 Q50 155 72 150 L75 168 Q50 176 25 168 Z'],
      panels: [{ x: 27, y: 88, w: 46, h: 58, rx: 6 }],
      lines: '',
      lamps: 'M22 14 L34 10 L32 16 Z M78 14 L66 10 L68 16 Z',
    },
    suv: {
      wheels: axle(30, 140, [3, 83], 14, 32),
      shell: 'M22 5 L78 5 Q88 7 88 20 L88 184 Q88 192 80 192 L20 192 Q12 192 12 184 L12 20 Q12 7 22 5 Z',
      glass: ['M19 54 L81 54 L77 76 L23 76 Z', 'M22 168 L78 168 L80 182 L20 182 Z'],
      panels: [{ x: 22, y: 80, w: 56, h: 84, rx: 3 }],
      lines: 'M26 82 V162 M74 82 V162 M30 100 H70 M30 144 H70',
      lamps: 'M15 9 H27 V14 H15 Z M73 9 H85 V14 H73 Z',
      spare: { cx: 50, cy: 192, r: 7 },
    },
    van: {
      wheels: axle(20, 150, [6, 82], 12, 28),
      shell: 'M26 4 Q50 0 74 4 Q84 8 85 22 L88 34 L88 194 Q88 197 84 197 L16 197 Q12 197 12 194 L12 34 L15 22 Q16 8 26 4 Z',
      glass: ['M18 30 Q50 22 82 30 L80 46 Q50 40 20 46 Z'],
      panels: [{ x: 18, y: 50, w: 64, h: 140, rx: 2 }],
      lines: ribs(18, 82, [70, 90, 110, 130, 150, 170]) + ' M50 188 V197',
      lamps: 'M20 8 L30 5 L29 11 Z M80 8 L70 5 L71 11 Z',
    },
    pickup: {
      wheels: axle(30, 146, [6, 82], 12, 30),
      shell: 'M28 6 Q50 1 72 6 Q85 10 86 28 L86 190 Q86 196 80 196 L20 196 Q14 196 14 190 L14 28 Q15 10 28 6 Z',
      glass: ['M22 54 Q50 44 78 54 L74 72 Q50 66 26 72 Z', 'M26 104 L74 104 L74 110 L26 110 Z'],
      panels: [
        { x: 26, y: 74, w: 48, h: 28, rx: 5 },
        { x: 20, y: 116, w: 60, h: 74, rx: 2, cls: 'bed' },
      ],
      lines: 'M32 118 V188 M44 118 V188 M56 118 V188 M68 118 V188',
      lamps: 'M21 12 L33 8 L31 14 Z M79 12 L67 8 L69 14 Z',
    },
    truck: {
      wheels: axle(16, 144, [4, 82], 14, 26, 40),
      shell: 'M18 2 L82 2 Q88 2 88 8 L88 44 L12 44 L12 8 Q12 2 18 2 Z',
      glass: ['M16 6 H84 V15 H16 Z'],
      panels: [
        { x: 18, y: 18, w: 64, h: 22, rx: 3 },
        { x: 8, y: 50, w: 84, h: 148, rx: 2, cls: 'box' },
      ],
      lines: ribs(8, 92, [70, 90, 110, 130, 150, 170]) + ' M50 190 V198',
      lamps: 'M14 3 H22 V6 H14 Z M78 3 H86 V6 H78 Z',
    },
  };

  const s = $derived(SHAPES[kind] ?? SHAPES.car);
</script>

<svg
  class="vehicle"
  class:painted={!!colour}
  viewBox="0 0 100 200"
  role="img"
  aria-label={label}
  style:--body={colour ?? undefined}
  data-kind={kind}
>
  <!-- Wheels first, under the body's edge. -->
  {#each s.wheels as w (w.w)}
    <rect class="wheel {levels[w.w]}" x={w.x} y={w.y} width={w.width} height={w.height} rx="3" />
  {/each}
  {#if kind === 'truck'}
    <rect class="hitch" x="44" y="43" width="12" height="8" />
  {/if}
  <path class="shell" d={s.shell} />
  {#each s.panels as p, i (i)}
    <rect class="panel {p.cls ?? 'roof'}" x={p.x} y={p.y} width={p.w} height={p.h} rx={p.rx} />
  {/each}
  {#each s.glass as g, i (i)}
    <path class="glass" d={g} />
  {/each}
  {#if s.lines}<path class="detail" d={s.lines} />{/if}
  <path class="lamp" d={s.lamps} />
  {#if s.spare}
    <circle class="spare-wheel" cx={s.spare.cx} cy={s.spare.cy} r={s.spare.r} />
  {/if}
</svg>

<style>
  .vehicle {
    --body: var(--surface-2);
    display: block;
    width: 100%;
    height: auto;
  }
  .shell,
  .box {
    fill: var(--body);
    stroke: var(--muted);
    stroke-width: 1.5;
  }
  .roof {
    fill: color-mix(in srgb, var(--body) 82%, var(--surface));
    stroke: var(--border);
  }
  .painted .roof {
    fill: color-mix(in srgb, var(--body) 85%, #000);
    stroke: color-mix(in srgb, var(--body) 60%, #000);
  }
  .bed {
    fill: color-mix(in srgb, var(--body) 55%, #222);
    stroke: var(--muted);
    stroke-width: 0.8;
  }
  .glass {
    fill: color-mix(in srgb, var(--accent) 25%, var(--surface));
    stroke: var(--muted);
    stroke-width: 0.8;
  }
  .detail {
    fill: none;
    stroke: color-mix(in srgb, var(--muted) 70%, transparent);
    stroke-width: 0.8;
  }
  .lamp {
    fill: var(--muted);
  }
  .hitch {
    fill: var(--muted);
  }
  .spare-wheel {
    fill: #2a2a2a;
    stroke: var(--muted);
    stroke-width: 1.2;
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
</style>
