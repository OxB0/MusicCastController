<script lang="ts">
  import { app, change, describe, hueOf, rooms, run, selectedRoom, theme, type Room } from './lib/store.svelte';
  import BrowseSheet from './parts/BrowseSheet.svelte';
  import ComputerBar from './parts/ComputerBar.svelte';
  import Icon from './parts/Icon.svelte';
  import RoomPanel from './parts/RoomPanel.svelte';
  import RoomRow from './parts/RoomRow.svelte';
  import SettingsSheet from './parts/SettingsSheet.svelte';
  import SmallSheets from './parts/SmallSheets.svelte';
  import SoundSheet from './parts/SoundSheet.svelte';

  type Kind = 'settings' | 'sound' | 'browse' | 'link' | 'remote' | 'timer' | 'routines' | 'speakers';
  let sheet = $state<{ kind: Kind; key: string; input?: string } | null>(null);
  let detail = $state(false);
  const list = $derived(rooms());
  const current = $derived(selectedRoom());
  const sheetRoom = $derived(list.find((r) => r.key === sheet?.key) ?? current);
  const active = $derived(list.filter((r) => describe(r).on).length);
  const show = (kind: Kind, room?: Room, input?: string) => (sheet = { kind, key: room?.key ?? '', input });
  const close = () => (sheet = null);
  $effect(() => { document.documentElement.dataset.theme = theme(); });
</script>

<div class={['layout', { detail }]}>
  <aside>
    <header>
      <div><h1>Rooms</h1><small>{active ? `${active} on` : list.length ? 'All off' : ''}</small></div>
      <button class="icon" aria-label="Routines" title="Routines" onclick={() => show('routines')}><Icon name="routine" /></button>
      <button class="icon" aria-label={theme() === 'dark' ? 'Use light theme' : 'Use dark theme'} title={theme() === 'dark' ? 'Use light theme' : 'Use dark theme'} onclick={() => change({ appearance: theme() === 'dark' ? 'light' : 'dark' })}><Icon name={theme() === 'dark' ? 'sun' : 'moon'} /></button>
      <button class="icon" aria-label="Refresh" title="Refresh" onclick={() => run('refresh')}><Icon name="refresh" /></button>
      <button class="icon" aria-label="Settings" title="Settings" onclick={() => show('settings')}><Icon name="settings" /></button>
    </header>
    {#if list.length}
      <ul>{#each list as room (room.key)}<RoomRow {room} selected={room.key === current?.key} onselect={() => { app.selected = room.key; detail = true; }} />{/each}</ul>
    {:else}
      <div class="searching"><b>Looking for your receivers…</b><p>They must be plugged in and on the same network as this device. You can also add one by its address in Settings.</p></div>
    {/if}
  </aside>
  <main>
    {#if current}{#key current.key}<RoomPanel room={current} onback={() => (detail = false)} onbrowse={(input) => show('browse', current, input)} onopen={(kind) => show(kind, current)} />{/key}{/if}
  </main>
  {#if app.caps.capture}<ComputerBar onspeakers={() => show('speakers')} />{/if}
</div>

{#if sheet?.kind === 'settings'}<SettingsSheet onclose={close} />
{:else if sheet && sheetRoom}
  <div style:--h={hueOf(sheetRoom)}>
    {#if sheet.kind === 'sound'}<SoundSheet room={sheetRoom} onclose={close} />
    {:else if sheet.kind === 'browse'}<BrowseSheet room={sheetRoom} input={sheet.input!} onclose={close} />
    {:else}<SmallSheets kind={sheet.kind} room={sheetRoom} onclose={close} />{/if}
  </div>
{/if}
{#if app.toast}<div class="toast" role="alert" popover="manual" {@attach (node) => node.showPopover()}><span dir="auto">{app.toast}</span><button class="icon" aria-label="Dismiss" onclick={() => (app.toast = '')}><Icon name="close" size={16} /></button></div>{/if}

<style>
  .layout { display: grid; grid-template: minmax(0, 1fr) auto / minmax(290px, 340px) minmax(0, 1fr); height: 100dvh; }
  aside { overflow-y: auto; padding: 18px 12px; }
  main { overflow-y: auto; }
  header { display: flex; align-items: center; padding: 0 0 14px 8px; }
  header div { flex: 1; display: flex; align-items: baseline; gap: 10px; }
  header h1 { font-size: 26px; font-weight: 640; letter-spacing: -.01em; } header small { color: var(--muted); white-space: nowrap; }
  header .icon { width: 36px; }
  ul { list-style: none; padding: 0; display: grid; gap: 4px; }
  .searching { padding: 24px 8px; display: grid; gap: 6px; } .searching p { color: var(--muted); }
  .toast { position: fixed; inset: auto auto 96px 50%; translate: -50%; margin: 0; border: 0; background: var(--text); color: var(--bg); border-radius: 16px; padding: 8px 8px 8px 18px; display: flex; align-items: center; gap: 10px; max-width: min(560px, calc(100vw - 24px)); }
  .toast .icon { color: inherit; }
  @media (max-width: 760px) { .layout { grid-template-columns: minmax(0, 1fr); } main, .detail aside { display: none; } .detail main { display: block; } }
</style>
