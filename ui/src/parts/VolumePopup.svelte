<script lang="ts">
  import { app, decibels, describe, hueOf, rooms, shownVolume, theme } from '../lib/store.svelte';
  import Icon from './Icon.svelte';
  let visible = $state(false);
  const rows = $derived(
    app.keyed.flatMap(({ id, zone, volume, mute }) => {
      if (!zone) return [{ key: id, name: app.speakers[id]?.name ?? 'Speaker', hue: 262, part: (volume ?? 0) / 100, text: `${Math.round(volume ?? 0)}%`, mute }];
      const room = rooms().find((r) => r.key === `${id}/${zone}`);
      if (!room) return [];
      const inDecibels = typeof room.device.zones[zone]?.actual_volume?.value === 'number';
      return [{ key: room.key, name: room.name, hue: hueOf(room), part: shownVolume(room) / describe(room).max, text: inDecibels ? `${decibels(room)} dB` : decibels(room), mute }];
    }),
  );
  $effect(() => { document.documentElement.dataset.theme = theme(); });
  $effect(() => {
    if (!app.keyed.length) return;
    visible = true;
    // The window itself goes away a little later, once this has faded.
    const timer = setTimeout(() => (visible = false), 1500);
    return () => clearTimeout(timer);
  });
</script>

<ul class={{ visible }}>
  {#each rows as row (row.key)}
    <li style:--h={row.hue} class={{ mute: row.mute }}>
      <span class="badge"><Icon name={row.mute ? 'mute' : 'volume'} size={18} /></span>
      <b dir="auto">{row.name}</b>
      <output>{row.mute ? 'Muted' : row.text}</output>
      <span class="bar"><i style:width="{Math.min(1, Math.max(0, row.part)) * 100}%"></i></span>
    </li>
  {/each}
</ul>

<style>
  :global(html), :global(body) { background: transparent !important; overflow: hidden; }
  ul { position: fixed; inset: auto 24px 18px; list-style: none; padding: 12px 16px 12px 12px; display: grid; gap: 10px; background: var(--panel); border: 1px solid var(--line); border-radius: 20px; box-shadow: 0 6px 18px rgb(0 0 0 / .32); opacity: 0; transition: opacity .2s; }
  ul.visible { opacity: 1; transition-duration: .06s; }
  li { display: grid; grid-template-columns: 36px minmax(0, 1fr) auto; column-gap: 12px; row-gap: 5px; align-items: center; }
  .badge { grid-row: 1 / 3; width: 36px; height: 36px; display: grid; place-items: center; border-radius: 11px; background: color-mix(in oklab, var(--c) 24%, transparent); color: var(--c-text); }
  b { font-weight: 560; font-size: 14px; line-height: 1.2; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  output { font-size: 13px; line-height: 1.2; color: var(--soft); font-variant-numeric: tabular-nums; }
  .bar { grid-column: 2 / 4; height: 5px; border-radius: 3px; background: var(--glass); overflow: hidden; }
  :global([data-theme='light']) .bar { background: rgb(20 18 30 / .16); }
  .bar i { display: block; height: 100%; border-radius: 3px; background: var(--c-text); transition: width .09s linear; }
  .mute .badge { background: var(--raised); color: var(--muted); }
  .mute .bar i { background: var(--muted); }
</style>
