<script lang="ts">
  import { onMount } from 'svelte';
  import L from 'leaflet';
  import 'leaflet/dist/leaflet.css';
  import type { Device, Observer } from '../lib/api';
  import { arc, ft8Data, snrText } from '../lib/ft8';

  let {
    stations,
    selectedId,
    tileUrl,
    onselect,
    home = null,
  }: {
    stations: Device[];
    selectedId: number | null;
    tileUrl: string;
    onselect: (id: number) => void;
    /** Station location (Settings → Passes). */
    home?: Observer | null;
  } = $props();

  let el: HTMLDivElement;
  let map = $state.raw<L.Map | null>(null);
  let dots: L.LayerGroup;
  let line: L.LayerGroup;
  let homeDot: L.CircleMarker | null = null;
  let fitted = false;
  const markers = new Map<number, L.CircleMarker>();

  const esc = (s: string) =>
    s.replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]!);

  /** First time there's something to show: frame it all. */
  function fitOnce(m: L.Map) {
    if (fitted || m.getSize().x === 0) return;
    const pts = stations.filter((d) => d.lat !== null).map((d) => [d.lat!, d.lon!] as L.LatLngTuple);
    if (!pts.length) return;
    fitted = true;
    if (home) pts.push([home.lat_deg, home.lon_deg]);
    m.fitBounds(L.latLngBounds(pts).pad(0.1), { maxZoom: 6 });
  }

  onMount(() => {
    const m = L.map(el, { worldCopyJump: true, minZoom: 1 }).setView([40, 0], 2);
    const osm = tileUrl.includes('openstreetmap.org');
    L.tileLayer(tileUrl, {
      // Locators are squares about 100 km across: closer in means nothing.
      maxZoom: 9,
      attribution: osm ? '&copy; <a href="https://www.openstreetmap.org/copyright">OpenStreetMap</a> contributors' : '',
      // The page sends no Referer; tile servers like OSM's ask for one.
      referrerPolicy: 'strict-origin-when-cross-origin',
    } as L.TileLayerOptions).addTo(m);
    line = L.layerGroup().addTo(m);
    dots = L.layerGroup().addTo(m);
    const ro = new ResizeObserver(() => {
      m.invalidateSize();
      fitOnce(m);
    });
    ro.observe(el);
    map = m;
    return () => {
      ro.disconnect();
      m.remove();
      map = null;
    };
  });

  $effect(() => {
    if (!map) return;
    homeDot?.remove();
    homeDot = home
      ? L.circleMarker([home.lat_deg, home.lon_deg], { radius: 7, className: 'ft8-home' }).bindTooltip('Home').addTo(map)
      : null;
  });

  $effect(() => {
    if (!map) return;
    const seen = new Set<number>();
    for (const d of stations) {
      if (d.lat === null || d.lon === null) continue;
      seen.add(d.id);
      const { band, snr, grid } = ft8Data(d);
      const tip = [d.dev_id ?? '', grid, band, snrText(snr)].filter(Boolean).map((s) => esc(s!)).join(' · ');
      let m = markers.get(d.id);
      if (!m) {
        m = L.circleMarker([d.lat, d.lon], { radius: 5, className: 'ft8-dot' })
          .bindTooltip(tip)
          .on('click', () => onselect(d.id))
          .addTo(dots);
        markers.set(d.id, m);
      }
      m.setLatLng([d.lat, d.lon]).setTooltipContent(tip);
      const sel = d.id === selectedId;
      m.setRadius(sel ? 8 : 5);
      m.getElement()?.classList.toggle('sel', sel);
      if (sel) m.bringToFront();
    }
    for (const [id, m] of markers) {
      if (seen.has(id)) continue;
      m.remove();
      markers.delete(id);
    }
    fitOnce(map);
  });

  // The path the selected station's signal took (the short way round).
  $effect(() => {
    if (!map) return;
    line.clearLayers();
    const s = stations.find((d) => d.id === selectedId);
    if (!home || !s || s.lat === null || s.lon === null) return;
    const segs = arc(home.lat_deg, home.lon_deg, s.lat, s.lon);
    if (segs.length) L.polyline(segs, { className: 'ft8-path', interactive: false }).addTo(line);
  });
</script>

<div class="map" bind:this={el} role="region" aria-label="FT8 station map"></div>

<style>
  .map {
    width: 100%;
    height: 100%;
    min-height: 420px;
    border-radius: 8px;
    background: var(--surface-2);
  }
  .map :global(.leaflet-tile-pane) {
    filter: var(--tile-filter);
  }
  .map :global(.leaflet-container),
  .map :global(.leaflet-control-attribution) {
    font: inherit;
    font-size: 11px;
  }
  .map :global(.ft8-dot) {
    stroke: var(--surface);
    stroke-width: 1.5;
    stroke-opacity: 1;
    fill: var(--accent);
    fill-opacity: 0.9;
  }
  .map :global(.ft8-dot.sel) {
    stroke: var(--text);
    stroke-width: 2.5;
  }
  .map :global(.ft8-home) {
    stroke: var(--text);
    stroke-width: 3;
    stroke-opacity: 1;
    fill: var(--surface);
    fill-opacity: 1;
  }
  .map :global(.ft8-path) {
    stroke: var(--accent);
    stroke-width: 2;
    stroke-opacity: 0.8;
    fill: none;
  }
</style>
