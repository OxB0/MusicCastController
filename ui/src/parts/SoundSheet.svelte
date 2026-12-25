<script lang="ts">
  import { tellRoom, type Room } from '../lib/store.svelte';
  import Sheet from './Sheet.svelte';
  import Slider from './Slider.svelte';
  let { room, onclose }: { room: Room; onclose: () => void } = $props();
  const status = $derived(room.device.zones[room.zone] ?? {});
  const zone = $derived(room.device.features?.zone?.find((z: any) => z.id === room.zone) ?? {});
  const has = (name: string) => zone.func_list?.includes(name);
  const range = (name: string) => zone.range_step?.find((r: any) => r.id === name);
  const words = (id: string) => id.replaceAll('_', ' ').replace(/^./, (c) => c.toUpperCase());

  const sliders = [
    { id: 'subwoofer_volume', label: 'Subwoofer', command: 'setSubwooferVolume' }, { id: 'dialogue_level', label: 'Dialogue level', command: 'setDialogueLevel' },
    { id: 'dialogue_lift', label: 'Dialogue lift', command: 'setDialogueLift' }, { id: 'balance', label: 'Balance', command: 'setBalance' },
    { id: 'dts_dialogue_control', label: 'DTS dialogue', command: 'setDtsDialogueControl' },
  ];
  const switches = [
    { id: 'pure_direct', label: 'Pure Direct', command: 'setPureDirect' }, { id: 'enhancer', label: 'Enhancer', command: 'setEnhancer' },
    { id: 'extra_bass', label: 'Extra bass', command: 'setExtraBass' }, { id: 'adaptive_drc', label: 'Even out loud and quiet', command: 'setAdaptiveDrc' },
    { id: 'mono', label: 'Mono', command: 'setMono' },
  ];
  const tone = (part: 'bass' | 'treble', value: number) =>
    tellRoom(room, 'setToneControl', { mode: 'manual', bass: status.tone_control.bass, treble: status.tone_control.treble, [part]: value });
</script>

<Sheet title="Sound in {room.name}" {onclose}>
  {#if has('sound_program')}
    <label class="field">Sound program
      <select value={status.sound_program} onchange={(e) => tellRoom(room, 'setSoundProgram', { program: e.currentTarget.value })}>
        {#each zone.sound_program_list ?? [] as id (id)}<option value={id}>{room.device.program_names[id] ?? words(id)}</option>{/each}
      </select></label>
  {/if}
  {#if has('surr_decoder_type')}
    <label class="field">Surround decoder
      <select value={status.surr_decoder_type} onchange={(e) => tellRoom(room, 'setSurroundDecoderType', { type: e.currentTarget.value })}>
        {#each (zone.surr_decoder_type_list ?? []).filter((t: string) => t !== 'toggle') as id (id)}<option value={id}>{words(id)}</option>{/each}
      </select></label>
  {/if}
  {#if has('tone_control') && status.tone_control && range('tone_control')}
    {#each ['bass', 'treble'] as const as part (part)}
      <label class="slide"><span>{words(part)}</span><Slider label={words(part)} min={range('tone_control').min} max={range('tone_control').max} value={status.tone_control[part]} onchange={(e) => tone(part, e)} /><output>{status.tone_control[part]}</output></label>
    {/each}
  {/if}
  {#each sliders.filter((s) => has(s.id) && range(s.id) && typeof status[s.id] === 'number') as s (s.id)}
    <label class="slide"><span>{s.label}</span><Slider label={s.label} min={range(s.id).min} max={range(s.id).max} step={range(s.id).step} value={status[s.id]} onchange={(e) => tellRoom(room, s.command, { value: e })} /><output>{status[s.id]}</output></label>
  {/each}
  {#each switches.filter((s) => has(s.id) && typeof status[s.id] === 'boolean') as s (s.id)}
    <label class="toggle"><span>{s.label}</span><input type="checkbox" role="switch" checked={status[s.id]} onchange={(e) => tellRoom(room, s.command, { enable: e.currentTarget.checked })} /></label>
  {/each}
</Sheet>
