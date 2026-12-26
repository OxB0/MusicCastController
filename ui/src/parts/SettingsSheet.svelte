<script lang="ts">
  import { app, change, run } from '../lib/store.svelte';
  import Sheet from './Sheet.svelte';
  import Slider from './Slider.svelte';
  let { onclose }: { onclose: () => void } = $props();
  let sources = $state<{ id: string; name: string; is_default: boolean }[]>([]);
  let autostart = $state(false);
  let address = $state('');
  let adding = $state(false);
  if (app.caps.capture) run<typeof sources>('sources').then((s) => (sources = s ?? []));
  if (app.caps.desktop) run<boolean>('autostart').then((a) => (autostart = !!a));
  async function add() {
    adding = true;
    if ((await run('add_receiver', { address })) !== undefined) address = '';
    adding = false;
  }
</script>

<Sheet title="Settings" {onclose}>
  {#if app.caps.capture}
    <h3>Computer audio</h3>
    <label class="field">Sound to send
      <select value={app.settings.source ?? ''} onchange={(e) => change({ source: e.currentTarget.value || null })}>
        <option value="">Whatever this computer is playing</option>
        {#each sources as s (s.id)}<option value={s.id}>{s.name}</option>{/each}
      </select></label>
    {#if app.settings.method === 'low_delay'}
      <label class="slide"><span>Delay</span><Slider label="Delay" min={300} max={2000} step={50} value={app.settings.latency_ms} onchange={(e) => change({ latency_ms: e })} /><output>{(app.settings.latency_ms / 1000).toFixed(2)} s</output></label>
      <p class="hint">How far the room trails this computer. Move it left until you hear gaps, then back a little.</p>
      {#if Object.keys(app.devices).length > 1}
        <h3>Line up rooms</h3>
        <p class="hint">If one room sounds late next to another, move it earlier.</p>
        {#each Object.values(app.devices) as device (device.id)}
          <label class="slide"><span dir="auto">{device.name}</span><Slider label={device.name} min={-300} max={300} step={5} value={app.settings.delays[device.id] ?? 0} onchange={async (e) => { const s = await run<any>('set_delay', { id: device.id, ms: e }); if (s) app.settings = s; }} /><output>{app.settings.delays[device.id] ?? 0} ms</output></label>
        {/each}
      {/if}
    {/if}
    {#if app.caps.keys}
      <label class="toggle"><span>Volume keys control the rooms while they play this computer</span><input type="checkbox" role="switch" checked={app.settings.volume_keys} onchange={(e) => change({ volume_keys: e.currentTarget.checked })} /></label>
      <label class="toggle"><span>Show the volume on screen when I press them</span><input type="checkbox" role="switch" disabled={!app.settings.volume_keys} checked={app.settings.volume_popup} onchange={(e) => change({ volume_popup: e.currentTarget.checked })} /></label>
      <label class="toggle"><span>Light the keyboard's mute key when the rooms are muted</span><input type="checkbox" role="switch" disabled={!app.settings.volume_keys} checked={app.settings.mute_light} onchange={(e) => change({ mute_light: e.currentTarget.checked })} /></label>
    {/if}
    {#if app.caps.mute}
      <label class="toggle"><span>Silence this computer's speakers while playing in a room</span><input type="checkbox" role="switch" checked={app.settings.silence_local} onchange={(e) => change({ silence_local: e.currentTarget.checked })} /></label>
    {/if}
  {/if}
  <h3>App</h3>
  <label class="field">Appearance
    <select value={app.settings.appearance} onchange={(e) => change({ appearance: e.currentTarget.value as 'system' | 'light' | 'dark' })}>
      <option value="system">Same as the system</option>
      <option value="light">Light</option>
      <option value="dark">Dark</option>
    </select></label>
  {#if app.caps.desktop}
    <label class="toggle"><span>Start when I sign in</span><input type="checkbox" role="switch" checked={autostart} onchange={async (e) => (autostart = !!(await run<boolean>('autostart', { set: e.currentTarget.checked })))} /></label>
    <label class="toggle"><span>Keep running when the window is closed</span><input type="checkbox" role="switch" checked={app.settings.close_to_tray} onchange={(e) => change({ close_to_tray: e.currentTarget.checked })} /></label>
  {/if}
  <form onsubmit={(e) => { e.preventDefault(); add(); }}>
    <label class="field">Add a receiver by address<input type="text" inputmode="decimal" placeholder="192.168.1.20" bind:value={address} /></label>
    <button class="chip" disabled={adding || !address.trim()}>{adding ? 'Looking…' : 'Add'}</button>
  </form>
  <p class="hint">Version {app.caps.version}</p>
</Sheet>

<style>
  h3 { font-size: 14px; margin-top: 6px; }
  form { display: flex; align-items: end; gap: 8px; }
  form label { flex: 1; }
</style>
