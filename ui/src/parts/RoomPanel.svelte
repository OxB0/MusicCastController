<script lang="ts">
  import { app, ask, castRoom, change, decibels, describe, hueOf, run, setVolume, shownVolume, tell, tellRoom, type Room } from '../lib/store.svelte';
  import { artwork, clock, frequency, inputIcon, inputName } from '../lib/names';
  import Cover from './Cover.svelte';
  import Icon from './Icon.svelte';
  import Slider from './Slider.svelte';
  type Open = 'link' | 'sound' | 'remote' | 'timer';
  let { room, onbrowse, onopen, onback }: { room: Room; onbrowse: (input: string) => void; onopen: (sheet: Open) => void; onback: () => void } = $props();

  const device = $derived(room.device);
  const id = $derived(device.id);
  const view = $derived(describe(room));
  const status = $derived(view.status);
  const zone = $derived(device.features?.zone?.find((z: any) => z.id === room.zone) ?? {});
  const can = (name: string) => zone.func_list?.includes(name);
  const failed = $derived(app.casts.find((c) => c.id === id && c.state === 'stopped' && c.message));
  let busy = $state(false);

  let allSources = $state(false);
  // The handful people use first; the rest is one press away.
  const COMMON = ['spotify', 'net_radio', 'bluetooth', 'usb', 'tuner', 'tv', 'hdmi1'];
  const inputs = $derived<string[]>((zone.input_list ?? []).filter((i: string) => i !== 'mc_link' && i !== 'airplay'));
  const shown = $derived(allSources ? [...COMMON.filter((i) => inputs.includes(i)), ...inputs.filter((i) => !COMMON.includes(i))] : inputs.filter((i) => COMMON.includes(i) || (view.on && status.input === i)).sort((a, b) => COMMON.indexOf(a) - COMMON.indexOf(b)));
  const BROWSABLE = ['net_radio', 'usb', 'server'];
  const SCENES = ['Movie Viewing', 'Radio Listening', 'Music Listening', 'NET Audio Listening', 'STB Viewing', 'Game Playing', 'TV Viewing'];

  let recent = $state<any[]>([]);
  let favourites = $state<any[]>([]);
  let stations = $state<any[]>([]);
  let playlists = $state<string[]>([]);
  let renaming = $state(0);

  const revision = (list: string) => app.revision[`${id}:${list}`];
  const numbered = (list: any[] = []) => list.map((entry, i) => ({ ...entry, num: i + 1 }));
  $effect(() => { revision('recent'); ask(id, 'netusb/getRecentInfo').then((r) => (recent = numbered(r?.recent_info).filter((e) => e.text))); });
  $effect(() => { revision('favourites'); ask(id, 'netusb/getPresetInfo').then((r) => (favourites = numbered(r?.preset_info).filter((e) => e.input !== 'unknown'))); });
  $effect(() => { revision('tuner'); ask(id, 'tuner/getPresetInfo', { band: 'common' }).then((r) => (stations = numbered(r?.preset_info).filter((e) => e.band !== 'unknown'))); });
  $effect(() => { ask(id, 'netusb/getMcPlaylistName').then((r) => (playlists = r?.name_list ?? [])); });

  const sceneName = (n: number) => app.settings.scene_names[`${room.key}/${n}`] ?? SCENES[n - 1] ?? `Scene ${n}`;
  function rename(n: number, name: string) {
    renaming = 0;
    const names = { ...app.settings.scene_names };
    if (name.trim()) names[`${room.key}/${n}`] = name.trim(); else delete names[`${room.key}/${n}`];
    change({ scene_names: names });
  }
  const pick = (input: string) => (BROWSABLE.includes(input) ? onbrowse(input) : tellRoom(room, 'setInput', { input }));
  const playback = (action: string) => tell(id, 'netusb/setPlayback', { playback: action });
  async function toggleCast() {
    busy = true;
    await castRoom(room, !view.cast);
    busy = false;
  }
</script>

{#snippet tiles(items: any[], play: (item: any) => void, name: (item: any) => string, from: (item: any) => string)}
  <div class="tiles">
    {#each items as item (item.num)}
      <button class="tile" onclick={() => play(item)}><Cover url={item.albumart_url ? artwork(device, item.albumart_url) : ''} seed={name(item)} icon={inputIcon(item.input ?? 'tuner')} /><b dir="auto">{name(item)}</b><small>{from(item)}</small></button>
    {/each}
  </div>
{/snippet}

<section style:--h={hueOf(room)}>
  <div class={['hero', { on: view.on }]}>
    {#if view.art}<img class="glow" src={view.art} alt="" />{/if}
    <button class="icon back" aria-label="Back to rooms" onclick={onback}><Icon name="back" /></button>
    <div class="art"><Cover url={view.art} icon={view.icon} hue={hueOf(room)} /></div>
    <div class="now">
      <h1 dir="auto">{room.name}</h1>
      <div class="track"><b dir="auto">{view.title || (device.online ? 'Off' : 'Not answering')}</b>{#if view.detail}<span dir="auto">{view.detail}</span>{/if}</div>
      {#if view.play?.total_time > 0}
        <div class="progress"><span>{clock(view.play.play_time)}</span><progress max={view.play.total_time} value={view.play.play_time} aria-label="Position"></progress><span>{clock(view.play.total_time)}</span></div>
      {/if}
      <div class="controls">
        {#if view.play}
          <button class="skip" aria-label="Previous" onclick={() => playback('previous')}><Icon name="previous" size={24} /></button>
          <button class="playpause" aria-label={view.playing ? 'Pause' : 'Play'} onclick={() => playback(view.playing ? 'pause' : 'play')}><Icon name={view.playing ? 'pause' : 'play'} size={26} /></button>
          <button class="skip" aria-label="Next" onclick={() => playback('next')}><Icon name="next" size={24} /></button>
        {:else if !view.on}
          <button class="pill solid" disabled={!device.online} onclick={() => tellRoom(room, 'setPower', { power: 'on' })}><Icon name="power" size={18} />Turn on</button>
        {/if}
        {#if app.caps.capture}<button class={['pill', { solid: view.cast }]} disabled={busy || !device.online} aria-pressed={!!view.cast} onclick={toggleCast}><Icon name="computer" size={18} />{view.connecting ? 'Cancel' : view.cast ? 'Stop computer audio' : 'Play computer audio'}</button>{/if}
      </div>
      {#if view.on}
        <div class="volume">
          <button class="icon" aria-label={status.mute ? 'Unmute' : 'Mute'} aria-pressed={!!status.mute} onclick={() => tellRoom(room, 'setMute', { enable: !status.mute })}><Icon name={status.mute ? 'mute' : 'volume'} /></button>
          <Slider value={shownVolume(room)} max={view.max} label="Volume" text={decibels(room)} oninput={(v) => setVolume(room, v)} />
          <output>{decibels(room)} dB</output>
        </div>
      {/if}
      {#if view.cast?.message}<p class="problem">{view.cast.message}</p>{/if}
      {#if failed}<p class="problem">{failed.message}<button onclick={async () => { await run('dismiss', { id }); app.casts = app.casts.filter((c) => c !== failed); }}>Dismiss</button></p>{/if}
    </div>
    <nav aria-label="Room options">
      <button class={{ lit: view.linked }} disabled={!device.online} onclick={() => onopen('link')}><Icon name="link" />Link rooms</button>
      <button disabled={!view.on} onclick={() => onopen('sound')}><Icon name="tune" />Sound</button>
      {#if can('cursor')}<button disabled={!view.on} onclick={() => onopen('remote')}><Icon name="remote" />Remote</button>{/if}
      {#if can('sleep')}<button class={{ lit: (status.sleep ?? 0) > 0 }} disabled={!view.on} onclick={() => onopen('timer')}><Icon name="timer" />{(status.sleep ?? 0) > 0 ? `${status.sleep} min` : 'Sleep timer'}</button>{/if}
    </nav>
  </div>

  <div class="rest">
    {#if favourites.length}<h2>Favourites</h2>{@render tiles(favourites, (i) => tell(id, 'netusb/recallPreset', { zone: room.zone, num: i.num }), (i) => i.text || `Favourite ${i.num}`, (i) => inputName(device, i.input))}{/if}

    <h2>Sources</h2>
    <div class="sources">
      {#each shown as input (input)}<button class={{ active: view.on && !view.cast && status.input === input }} onclick={() => pick(input)}><Icon name={inputIcon(input)} size={22} /><span>{inputName(device, input)}</span></button>{/each}
      <button class="more" onclick={() => (allSources = !allSources)}><Icon name={allSources ? 'up' : 'down'} size={22} /><span>{allSources ? 'Show fewer' : `${inputs.length - shown.length} more`}</span></button>
    </div>

    {#if recent.length}<h2>Recently played</h2>{@render tiles(recent.slice(0, 18), (i) => tell(id, 'netusb/recallRecentItem', { zone: room.zone, num: i.num }), (i) => i.text, (i) => inputName(device, i.input))}{/if}
    {#if stations.length}<h2>Radio stations</h2>{@render tiles(stations, (i) => tell(id, 'tuner/recallPreset', { zone: room.zone, band: 'common', num: i.num }), (i) => i.text || frequency(i.band, i.number), (i) => i.band.toUpperCase())}{/if}

    {#if can('scene') && zone.scene_num}
      <h2>Scenes</h2>
      <ol class="scenes">
        {#each { length: zone.scene_num }, i}
          {const n = $derived(i + 1)}
          <li>
            {#if renaming === n}
              <!-- svelte-ignore a11y_autofocus -->
              <input type="text" autofocus value={sceneName(n)} aria-label="Scene name" onblur={(e) => rename(n, e.currentTarget.value)} onkeydown={(e) => e.key === 'Enter' && e.currentTarget.blur()} />
            {:else}
              <button class="scene" onclick={() => tellRoom(room, 'recallScene', { num: n })}><i>{n}</i><span dir="auto">{sceneName(n)}</span></button>
              <button class="icon rename" aria-label="Rename {sceneName(n)}" onclick={() => (renaming = n)}><Icon name="edit" size={15} /></button>
            {/if}
          </li>
        {/each}
      </ol>
    {/if}
    {#if playlists.length}
      <h2>MusicCast playlists</h2>
      <div class="chips">{#each playlists as name, i (i)}<button class="chip" onclick={() => tell(id, 'netusb/manageMcPlaylist', { bank: i + 1, type: 'play', index: 0, zone: room.zone })}><span dir="auto">{name}</span></button>{/each}</div>
    {/if}
    <p class="hint">{device.model}, {room.zone === 'main' ? 'main zone' : room.zone.replace('zone', 'zone ')}, {device.address}</p>
  </div>
</section>

<style>
  .hero { position: relative; isolation: isolate; overflow: hidden; display: grid; grid-template-columns: clamp(150px, 21vw, 248px) minmax(0, 1fr); gap: 20px 36px; padding: 40px 40px 26px; background: linear-gradient(180deg, color-mix(in oklab, var(--c) 9%, var(--bg)), var(--bg)); }
  .hero.on { background: linear-gradient(180deg, color-mix(in oklab, var(--c) 44%, var(--bg)), color-mix(in oklab, var(--c) 16%, var(--bg)) 62%, var(--bg)); }
  .glow { position: absolute; inset: -30%; width: 160%; height: 130%; object-fit: cover; filter: blur(70px) saturate(1.4); opacity: .5; z-index: -1; mask-image: linear-gradient(#000 45%, transparent); }
  .back { display: none; }
  .art { border-radius: 26px; align-self: start; box-shadow: 0 18px 50px rgb(0 0 0 / .32); }
  .hero:not(.on) .art { filter: saturate(.4) brightness(.6); box-shadow: none; }
  :global([data-theme='light']) .hero:not(.on) .art { filter: saturate(.4) brightness(1.1); opacity: .7; }
  .now { display: grid; gap: 14px; align-content: center; min-width: 0; }
  h1 { font-size: clamp(32px, 4.4vw, 56px); font-weight: 640; line-height: 1.05; letter-spacing: -.02em; text-align: left; }
  .track { display: grid; text-align: left; }
  .track > * { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .track b { font-size: 19px; font-weight: 500; } .track span { color: var(--soft); }
  .controls { display: flex; flex-wrap: wrap; align-items: center; gap: 10px; }
  .playpause { width: 56px; height: 56px; border-radius: 50%; background: var(--text); color: var(--bg); display: grid; place-items: center; }
  .skip { width: 44px; height: 44px; display: grid; place-items: center; border-radius: 50%; }
  .skip:hover { background: var(--raised); }
  .pill { display: inline-flex; align-items: center; gap: 9px; min-height: 46px; padding: 0 20px; border-radius: 999px; background: var(--glass); font-weight: 520; }
  .pill.solid { background: var(--text); color: var(--bg); }
  .volume { display: flex; align-items: center; gap: 10px; max-width: 560px; margin-left: -10px; }
  .volume output { min-width: 68px; font-variant-numeric: tabular-nums; text-align: right; color: var(--soft); font-size: 14px; }
  .volume .icon { color: var(--text); }
  .progress { display: flex; align-items: center; gap: 12px; max-width: 560px; font-size: 13px; color: var(--soft); font-variant-numeric: tabular-nums; }
  progress { flex: 1; height: 4px; }
  .problem { color: var(--bad); font-size: 14px; } .problem button { text-decoration: underline; margin-left: 10px; min-height: 32px; }
  nav { grid-column: 1 / -1; display: flex; flex-wrap: wrap; gap: 4px; margin-left: -12px; }
  nav button { display: flex; align-items: center; gap: 9px; min-height: 42px; padding: 0 13px; border-radius: 999px; color: var(--soft); }
  nav button:not(:disabled):hover { background: var(--glass); color: var(--text); } nav .lit { color: var(--c-text); }
  .rest { padding: 0 40px 44px; }
  h2 { font-size: 20px; font-weight: 580; margin: 28px 0 12px; }
  .tiles { display: grid; grid-template-columns: repeat(auto-fill, minmax(128px, 1fr)); gap: 18px 16px; }
  .tile { display: grid; text-align: left; min-width: 0; border-radius: 16px; align-content: start; }
  .tile b { font-weight: 500; font-size: 14px; margin-top: 9px; } .tile small { color: var(--muted); font-size: 13px; }
  .tile b, .tile small { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .tile :global(.cover) { transition: scale .18s; } .tile:hover :global(.cover) { scale: 1.03; }
  .sources { display: grid; grid-template-columns: repeat(auto-fill, minmax(108px, 1fr)); gap: 8px; margin: 0 -8px; }
  .sources button { display: grid; justify-items: center; gap: 8px; padding: 15px 6px 13px; border-radius: 16px; color: var(--soft); font-size: 14px; }
  .sources button:hover { background: var(--raised); color: var(--text); }
  .sources .active { background: color-mix(in oklab, var(--c) 24%, transparent); color: var(--c-text); }
  .scenes { list-style: none; padding: 0; display: grid; grid-template-columns: repeat(auto-fill, minmax(215px, 1fr)); gap: 2px 12px; margin: 0 -10px; }
  .scenes li { display: flex; align-items: center; border-radius: 13px; } .scenes li:hover { background: var(--raised); }
  .scene { flex: 1; min-width: 0; display: flex; align-items: center; gap: 13px; min-height: 48px; padding: 0 10px; text-align: left; }
  .scene i { font-style: normal; font-weight: 600; font-size: 18px; color: var(--c-text); min-width: 14px; }
  .rename { opacity: 0; } li:hover .rename, .rename:focus-visible { opacity: 1; }
  .rest > .hint { margin-top: 32px; }
  @media (max-width: 1000px) { .hero { padding: 28px 26px 20px; gap: 18px 26px; } .rest { padding: 0 26px 36px; } }
  @media (max-width: 760px) {
    .back { display: grid; color: var(--text); margin-left: -8px; } .hero { grid-template-columns: 1fr; padding: 10px 18px 16px; }
    .art { width: min(62vw, 250px); justify-self: center; } .rest { padding: 0 18px 32px; }
    .tiles { grid-template-columns: repeat(auto-fill, minmax(104px, 1fr)); }
  }
</style>
