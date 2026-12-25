<script lang="ts">
  import type { RadioState, User } from '../lib/api';
  import SdrDevices from './SdrDevices.svelte';
  import AdsbSettings from './AdsbSettings.svelte';
  import ExtraReceivers from './ExtraReceivers.svelte';
  import DecoderSettings from './DecoderSettings.svelte';
  import Ft8Settings from './Ft8Settings.svelte';
  import AprsSettings from './AprsSettings.svelte';
  import SstvSettings from './SstvSettings.svelte';
  import MeshSettings from './MeshSettings.svelte';
  import LocationSettings from './LocationSettings.svelte';
  import ScheduleSettings from './ScheduleSettings.svelte';
  import RotationSettings from './RotationSettings.svelte';
  import RepeaterSettings from './RepeaterSettings.svelte';
  import MeshObserver from './MeshObserver.svelte';
  import Integrations from './Integrations.svelte';
  import Users from './Users.svelte';
  import SystemInfo from './SystemInfo.svelte';
  import About from './About.svelte';

  import type { DecoderTab, SettingsTab } from '../lib/route';

  let {
    radio,
    me,
    tab = $bindable('receiver'),
    decoderTab = $bindable('ism'),
  }: {
    radio: RadioState | null;
    me: User;
    tab?: SettingsTab;
    decoderTab?: DecoderTab;
  } = $props();

  const DECODER_TABS: { id: DecoderTab; label: string }[] = [
    { id: 'ism', label: 'ISM (rtl_433)' },
    { id: 'aprs', label: 'APRS' },
    { id: 'ft8', label: 'FT8' },
    { id: 'sstv', label: 'SSTV' },
    { id: 'mesh', label: 'Mesh' },
  ];

  const isAdmin = $derived(me.role === 'admin');
  const ALL_TABS: { id: SettingsTab; label: string; admin: boolean }[] = [
    { id: 'receiver', label: 'Receiver', admin: true },
    { id: 'decoders', label: 'Decoders', admin: true },
    { id: 'rotation', label: 'Rotation', admin: true },
    { id: 'passes', label: 'Passes', admin: true },
    { id: 'integrations', label: 'Integrations', admin: true },
    { id: 'users', label: 'Users', admin: true },
    { id: 'system', label: 'System', admin: true },
    { id: 'about', label: 'Help & about', admin: true },
  ];
  const TABS = $derived(ALL_TABS.filter((t) => isAdmin || !t.admin));

  // Settings are admin only; bookmarks live in the receiver's slide-out manager.
  $effect(() => {
    if (TABS.length && !TABS.some((t) => t.id === tab)) tab = TABS[0].id;
  });
</script>

<div class="settings">
  <div class="tabs" role="tablist" aria-label="Settings sections">
    {#each TABS as t (t.id)}
      <button
        type="button"
        role="tab"
        id="settings-tab-{t.id}"
        aria-selected={tab === t.id}
        aria-controls="settings-panel"
        class:active={tab === t.id}
        onclick={() => (tab = t.id)}>{t.label}</button
      >
    {/each}
  </div>

  <div class="panels" id="settings-panel" role="tabpanel" aria-labelledby="settings-tab-{tab}">
    {#if tab === 'receiver'}
      <SdrDevices {radio} isAdmin={true} />
      <AdsbSettings />
      <ExtraReceivers />
    {:else if tab === 'decoders'}
      <div class="subtabs" role="tablist" aria-label="Decoders">
        {#each DECODER_TABS as t (t.id)}
          <button
            type="button"
            role="tab"
            aria-selected={decoderTab === t.id}
            class:active={decoderTab === t.id}
            onclick={() => (decoderTab = t.id)}>{t.label}</button
          >
        {/each}
      </div>
      <div class="single">
        {#if decoderTab === 'ism'}
          <DecoderSettings {radio} />
        {:else if decoderTab === 'aprs'}
          <AprsSettings {radio} />
        {:else if decoderTab === 'ft8'}
          <Ft8Settings {radio} />
        {:else if decoderTab === 'sstv'}
          <SstvSettings {radio} />
        {:else}
          <MeshSettings />
        {/if}
      </div>
    {:else if tab === 'rotation'}
      <RotationSettings {radio} />
    {:else if tab === 'passes'}
      <LocationSettings />
      <ScheduleSettings {radio} />
    {:else if tab === 'integrations'}
      <Integrations />
      <RepeaterSettings />
      <MeshObserver />
    {:else if tab === 'users'}
      <Users {me} />
    {:else if tab === 'system'}
      <SystemInfo />
    {:else if tab === 'about'}
      <About />
    {/if}
  </div>
</div>

<style>
  .settings {
    display: grid;
    grid-template-columns: 180px minmax(0, 1fr);
    gap: 16px;
    align-items: start;
  }
  .tabs {
    display: grid;
    gap: 4px;
    position: sticky;
    top: 70px;
  }
  .tabs button {
    text-align: left;
    background: transparent;
    border-color: transparent;
  }
  .tabs button.active {
    background: var(--surface-2);
    border-color: var(--border);
    font-weight: 600;
  }
  .panels {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(min(100%, 380px), 1fr));
    gap: 16px;
    align-items: start;
    min-width: 0;
  }
  .subtabs {
    grid-column: 1 / -1;
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    border-bottom: 1px solid var(--border);
    padding-bottom: 8px;
  }
  .subtabs button {
    background: transparent;
    border-color: transparent;
  }
  .subtabs button.active {
    background: var(--surface-2);
    border-color: var(--border);
    font-weight: 600;
  }
  .single {
    grid-column: 1 / -1;
    max-width: 820px;
    min-width: 0;
  }
  @media (max-width: 760px) {
    .settings {
      grid-template-columns: minmax(0, 1fr);
    }
    .tabs {
      position: static;
      display: flex;
      overflow-x: auto;
      scrollbar-width: none;
      border-bottom: 1px solid var(--border);
      padding-bottom: 6px;
    }
    .tabs button {
      flex: none;
    }
  }
</style>
