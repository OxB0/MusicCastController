<script lang="ts">
  import { decibels, describe, hueOf, setVolume, shownVolume, tellRoom, type Room } from '../lib/store.svelte';
  import Cover from './Cover.svelte';
  import Icon from './Icon.svelte';
  import Slider from './Slider.svelte';
  let { room, selected, onselect }: { room: Room; selected: boolean; onselect: () => void } = $props();
  const view = $derived(describe(room));
  const online = $derived(room.device.online);
</script>

<li class={{ selected, on: view.on }} style:--h={hueOf(room)}>
  <button class="open" onclick={onselect} aria-pressed={selected}>
    <span class="art"><Cover url={view.art} icon={view.icon} hue={hueOf(room)} /></span>
    <span class="text"><b dir="auto">{room.name}</b><small dir="auto">{!online ? 'Not answering' : view.on || view.cast ? (view.cast ? view.detail : view.title) : 'Off'}</small></span>
    {#if view.playing}<span class="bars" aria-hidden="true"><i></i><i></i><i></i></span>{/if}
  </button>
  <button class={['icon', 'power', { lit: view.on }]} aria-label="{view.on ? 'Turn off' : 'Turn on'} {room.name}" aria-pressed={view.on} disabled={!online} onclick={() => tellRoom(room, 'setPower', { power: view.on ? 'standby' : 'on' })}><Icon name="power" size={19} /></button>
  {#if view.on}<div class="volume"><Slider value={shownVolume(room)} max={view.max} label="Volume in {room.name}" text={decibels(room)} oninput={(v) => setVolume(room, v)} /></div>{/if}
</li>

<style>
  li { display: grid; grid-template-columns: 1fr auto; align-items: center; border-radius: 18px; padding: 8px; transition: background .2s; }
  li.selected { background: color-mix(in oklab, var(--c) 17%, transparent); }
  li:not(.selected):hover { background: var(--raised); }
  .open { display: flex; align-items: center; gap: 13px; min-width: 0; text-align: left; }
  .art { width: 46px; border-radius: 13px; flex: none; }
  li:not(.on) .art { filter: saturate(.35) brightness(.62); }
  :global([data-theme='light']) li:not(.on) .art { filter: saturate(.35) brightness(1.15); opacity: .7; }
  .text { display: grid; min-width: 0; flex: 1; }
  .text b { font-weight: 560; font-size: 16px; }
  .text small { color: var(--muted); font-size: 13px; }
  .text > * { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .power.lit { color: var(--c-text); }
  .volume { grid-column: 1 / -1; padding: 2px 10px 2px 59px; }
  .bars { display: flex; align-items: end; gap: 2px; height: 14px; margin-right: 4px; }
  .bars i { width: 3px; height: 100%; border-radius: 2px; background: var(--c-text); transform-origin: bottom; animation: bounce 1s ease-in-out infinite alternate; }
  .bars i:nth-child(2) { animation-duration: .7s; } .bars i:nth-child(3) { animation-duration: 1.25s; }
  @keyframes bounce { from { transform: scaleY(.25); } to { transform: scaleY(1); } }
</style>
