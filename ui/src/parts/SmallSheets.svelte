<script lang="ts">
  import { app, change, link, otherSpeakers, rooms, run, tellRoom, castFor, type Room } from '../lib/store.svelte';
  import type { Routine } from '../lib/api';
  import Icon from './Icon.svelte';
  import Sheet from './Sheet.svelte';
  import Slider from './Slider.svelte';
  let { kind, room, onclose }: { kind: 'link' | 'remote' | 'timer' | 'routines' | 'speakers'; room: Room; onclose: () => void } = $props();
  const zone = $derived(room.device.features?.zone?.find((z: any) => z.id === room.zone) ?? {});
  const status = $derived(room.device.zones[room.zone] ?? {});

  // Linking
  const others = $derived(rooms().filter((r) => r.device.id !== room.device.id));
  const members = () => {
    const clients = (room.device.link?.client_list ?? []).map((c: any) => c.ip_address);
    return new Set(rooms().filter((r) => clients.includes(r.device.address) && r.device.zones[r.zone]?.input === 'mc_link').map((r) => r.key));
  };
  let chosen = $state(new Set<string>());
  let working = $state(false);
  $effect(() => { if (kind === 'link') chosen = members(); });
  const pcAudio = $derived(!!castFor(room.device.id, room.zone));
  async function applyLink() {
    working = true;
    const picked = others.filter((r) => chosen.has(r.key)).map((r) => ({ device: r.device.id, zone: r.zone }));
    if ((await link(room, picked)) !== undefined) onclose();
    working = false;
  }
  const toggle = (key: string) => { const next = new Set(chosen); next.has(key) ? next.delete(key) : next.add(key); chosen = next; };

  // Routines
  let name = $state('');
  const save = () => {
    const routine: Routine = {
      id: crypto.randomUUID(), name: name.trim() || `Routine ${app.settings.routines.length + 1}`,
      rooms: rooms().filter((r) => r.device.online).map((r) => {
        const s = r.device.zones[r.zone] ?? {}, on = s.power === 'on';
        return { device: r.device.id, zone: r.zone, power: on, ...(on ? { volume: s.volume, input: s.input } : {}), computer_audio: !!castFor(r.device.id, r.zone) };
      }),
    };
    name = '';
    change({ routines: [...app.settings.routines, routine] });
  };
  const describe = (r: Routine) => {
    const on = r.rooms.filter((x) => x.power).map((x) => app.devices[x.device]?.zone_names[x.zone] ?? 'a missing room');
    return on.length ? `On: ${on.join(', ')}` : 'Everything off';
  };
</script>

{#if kind === 'link'}
  <Sheet title="Play {room.name} in other rooms" {onclose}>
    {#if pcAudio}
      <p class="hint">This room is playing computer audio, which cannot be shared this way. Press “Play computer audio” on each room you want instead. They play in step.</p>
    {:else}
      {#each others as other (other.key)}
        <label class="toggle"><span dir="auto">{other.name}</span><input type="checkbox" role="switch" checked={chosen.has(other.key)} onchange={() => toggle(other.key)} disabled={!other.device.online} /></label>
      {/each}
      <button class="primary" disabled={working} onclick={applyLink}>{working ? 'Linking…' : chosen.size ? 'Link rooms' : 'Unlink all'}</button>
      {#if room.device.link?.role === 'client'}<button class="chip" onclick={async () => { await run('unlink', { id: room.device.id }); onclose(); }}>Leave the group</button>{/if}
    {/if}
  </Sheet>
{:else if kind === 'remote'}
  <Sheet title="Remote for {room.name}" {onclose}>
    <div class="pad">
      {#each [['up', 'up'], ['left', 'back'], ['select', ''], ['right', 'forward'], ['down', 'down']] as [cursor, icon] (cursor)}
        <button style:grid-area={cursor} aria-label={cursor} onclick={() => tellRoom(room, 'controlCursor', { cursor })}>{#if icon}<Icon name={icon} />{:else}OK{/if}</button>
      {/each}
    </div>
    <div class="chips">
      <button class="chip" onclick={() => tellRoom(room, 'controlCursor', { cursor: 'return' })}>Return</button>
      {#each (zone.menu_list ?? []).filter((m: string) => ['on_screen', 'top_menu', 'menu', 'option', 'display', 'home'].includes(m)) as menu (menu)}
        <button class="chip" onclick={() => tellRoom(room, 'controlMenu', { menu })}>{menu === 'on_screen' ? 'Setup' : menu.replace('_', ' ').replace(/^./, (c: string) => c.toUpperCase())}</button>
      {/each}
    </div>
  </Sheet>
{:else if kind === 'timer'}
  <Sheet title="Turn {room.name} off after" {onclose}>
    <div class="chips">{#each [0, 30, 60, 90, 120] as minutes (minutes)}<button class={['chip', { lit: (status.sleep ?? 0) === minutes }]} onclick={() => tellRoom(room, 'setSleep', { sleep: minutes })}>{minutes ? `${minutes} minutes` : 'No timer'}</button>{/each}</div>
  </Sheet>
{:else if kind === 'routines'}
  <Sheet title="Routines" {onclose}>
    {#each app.settings.routines as routine (routine.id)}
      <div class="routine"><button class="chip" onclick={() => run('run_routine', { id: routine.id })}><Icon name="play" size={15} />Run</button>
        <div><b dir="auto">{routine.name}</b><small dir="auto">{describe(routine)}</small></div>
        <button class="icon" aria-label="Delete {routine.name}" onclick={() => change({ routines: app.settings.routines.filter((r) => r.id !== routine.id) })}><Icon name="trash" /></button></div>
    {:else}<p class="hint">A routine brings every room back to how it is now: power, volume, source and computer audio.</p>{/each}
    <form onsubmit={(e) => { e.preventDefault(); save(); }}><input type="text" placeholder="Name, for example Dinner" bind:value={name} dir="auto" aria-label="Routine name" /><button class="primary">Save rooms as they are</button></form>
  </Sheet>
{:else}
  <Sheet title="Other AirPlay speakers" {onclose}>
    {#each otherSpeakers() as speaker (speaker.id)}
      {const cast = $derived(castFor(speaker.id))}
      <label class="toggle"><span><b dir="auto">{speaker.name}</b><small>{speaker.unsupported ?? cast?.message ?? (cast ? { connecting: 'Connecting…', starting: 'Connecting…', streaming: 'Playing this computer', reconnecting: 'Reconnecting…', stopped: 'Stopped' }[cast.state] : speaker.model)}</small></span>
        <input type="checkbox" role="switch" disabled={!!speaker.unsupported} checked={!!cast && cast.state !== 'stopped'} onchange={(e) => run('cast_speaker', { id: speaker.id, on: e.currentTarget.checked })} /></label>
      {#if cast && cast.state !== 'stopped'}
        <label class="slide"><span>Volume</span><Slider label="Volume" value={app.settings.volumes[speaker.id] ?? 30} oninput={(e) => { app.settings.volumes[speaker.id] = e; run('speaker_volume', { id: speaker.id, percent: e }); }} /><output>{app.settings.volumes[speaker.id] ?? 30}%</output></label>
      {/if}
    {:else}<p class="hint">No other AirPlay speakers were found on this network.</p>{/each}
  </Sheet>
{/if}

<style>
  .pad { display: grid; gap: 8px; justify-content: center; grid-template: '. up .' 64px 'left select right' 64px '. down .' 64px / 64px 64px 64px; }
  .pad button { background: var(--raised); border-radius: 14px; display: grid; place-items: center; font-weight: 650; }
  .routine { display: flex; align-items: center; gap: 12px; }
  .routine div { flex: 1; min-width: 0; display: grid; }
  .routine small, .toggle small { color: var(--muted); font-size: 13px; }
  .toggle span { display: grid; }
  form { display: grid; gap: 8px; border-top: 1px solid var(--line); padding-top: 14px; }
</style>
