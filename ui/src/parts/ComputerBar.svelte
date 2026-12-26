<script lang="ts">
  import { app, castState, change, otherSpeakers, run } from '../lib/store.svelte';
  import { backend } from '../lib/api';
  import Icon from './Icon.svelte';
  let { onspeakers }: { onspeakers: () => void } = $props();
  let level = $state(0);
  const live = $derived(app.casts.filter((c) => c.state !== 'stopped'));
  const names = $derived(live.flatMap((c) => (c.zones.length ? c.zones.map((z) => app.devices[c.id]?.zone_names[z]?.trim() ?? c.name) : [c.name])));
  const playing = $derived(live.some((c) => (c.zones.length ? c.zones : ['']).some((z) => castState(c, z) === 'streaming')));
  const problem = $derived(live.length && app.capture && 'Err' in app.capture ? app.capture.Err : '');
  const source = $derived(app.capture && 'Ok' in app.capture ? app.capture.Ok : '');

  $effect(() => {
    if (!live.length) { level = 0; return; }
    const timer = setInterval(async () => {
      if (document.hidden) return;
      const peak = await backend.call<number>('level').catch(() => 0);
      level = Math.max(Math.sqrt(peak), level * 0.8);
    }, 100);
    return () => clearInterval(timer);
  });
</script>

<footer class={{ live: live.length > 0 }} aria-label="Computer audio">
  <div class="who">
    <span class="badge"><Icon name="computer" size={22} /></span>
    <div><b dir="auto">{live.length ? names.join(', ') : 'Computer audio'}</b><small class={{ bad: problem }}>{problem || (playing ? source || 'Playing this computer' : live.length ? 'Connecting…' : 'Not playing in any room')}</small></div>
  </div>
  <div class="meter" aria-hidden="true">{#each { length: 28 }, i}<i class={{ hot: level * 28 > i }}></i>{/each}</div>
  <div class="tools">
    {#if otherSpeakers().length}<button class="icon" aria-label="Other AirPlay speakers" title="Other AirPlay speakers" onclick={onspeakers}><Icon name="cast" /></button>{/if}
    <div class="modes" role="radiogroup" aria-label="Streaming method">
      {#each [['low_delay', 'Low delay', 'Under a second behind the picture'], ['steady', 'Steady', 'Fewest dropouts. A couple of seconds behind.']] as const as [id, label, hint] (id)}
        <button role="radio" aria-checked={app.settings.method === id} title={hint} onclick={() => app.settings.method !== id && change({ method: id })}>{label}</button>
      {/each}
    </div>
    {#if live.length}<button class="stop" onclick={() => run('stop_all')}>Stop</button>{/if}
  </div>
</footer>

<style>
  footer { grid-column: 1 / -1; display: grid; grid-template-columns: minmax(0, 1fr) auto minmax(0, 1fr); align-items: center; gap: 24px; padding: 12px 20px; background: var(--panel); }
  .who { display: flex; align-items: center; gap: 13px; min-width: 0; }
  .who div { display: grid; min-width: 0; }
  .who div > * { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .who b { font-weight: 560; } .who small { color: var(--muted); font-size: 13px; } .who .bad { color: var(--bad); }
  .badge { width: 46px; height: 46px; flex: none; display: grid; place-items: center; border-radius: 13px; background: var(--raised); color: var(--muted); }
  .live .badge { background: var(--text); color: var(--bg); }
  .meter { display: flex; align-items: center; gap: 3px; }
  .meter i { width: 4px; height: 18px; border-radius: 2px; background: var(--raised); transition: background .12s; }
  .meter .hot { background: var(--text); }
  .tools { display: flex; align-items: center; justify-content: flex-end; gap: 10px; }
  .modes { display: flex; background: var(--raised); border-radius: 999px; padding: 3px; }
  .modes button { padding: 7px 15px; border-radius: 999px; font-size: 14px; color: var(--muted); white-space: nowrap; }
  .modes [aria-checked='true'] { background: var(--lift); color: var(--text); }
  .stop { background: var(--text); color: var(--bg); font-weight: 560; border-radius: 999px; padding: 9px 20px; }
  @media (max-width: 1000px) { footer { grid-template-columns: minmax(0, 1fr) auto; } .meter { display: none; } }
  @media (max-width: 560px) { footer { padding: 10px 12px; gap: 10px; grid-template-columns: minmax(0, 1fr); } .tools { justify-content: space-between; } }
</style>
