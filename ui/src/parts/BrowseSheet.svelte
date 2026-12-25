<script lang="ts">
  import { ask, tell, tellRoom, type Room } from '../lib/store.svelte';
  import { inputName } from '../lib/names';
  import Icon from './Icon.svelte';
  import Sheet from './Sheet.svelte';
  let { room, input, onclose }: { room: Room; input: string; onclose: () => void } = $props();
  const id = $derived(room.device.id);
  const SIZE = 8;
  let menu = $state<any>(null);
  let items = $state<any[]>([]);
  let loading = $state(true);
  let failed = $state(false);

  async function load(reset = true) {
    loading = true;
    const index = reset ? 0 : items.length;
    const page = await ask(id, 'netusb/getListInfo', { input, index, size: SIZE, lang: 'en' });
    failed = !page;
    if (page) {
      menu = page;
      const rows = page.list_info.map((row: any, i: number) => ({ ...row, index: index + i }));
      items = reset ? rows : [...items, ...rows];
    }
    loading = false;
  }
  const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));
  async function open(item: any) {
    const folder = item.attribute & 0b10, playable = item.attribute & 0b100;
    if (folder) {
      loading = true;
      if (await tell(id, 'netusb/setListControl', { list_id: 'main', type: 'select', index: item.index, zone: room.zone })) { await wait(500); await load(); } else loading = false;
    } else if (playable) await tell(id, 'netusb/setListControl', { list_id: 'main', type: 'play', index: item.index, zone: room.zone });
  }
  async function back() {
    if (await tell(id, 'netusb/setListControl', { list_id: 'main', type: 'return', zone: room.zone })) { await wait(400); await load(); }
  }
  async function begin() {
    // The receiver only lists a source once a room is using it.
    const status = room.device.zones[room.zone];
    if (status?.power !== 'on') { await tellRoom(room, 'setPower', { power: 'on' }); await wait(1500); }
    if (status?.input !== input) { await tellRoom(room, 'setInput', { input, mode: 'autoplay_disabled' }); await wait(1200); }
    await load();
  }
  begin();
</script>

<Sheet title={menu?.menu_name || inputName(room.device, input)} {onclose}>
  {#if menu?.menu_layer > 0}<button class="chip" onclick={back}><Icon name="back" size={17} />Back</button>{/if}
  <div class="list">
    {#each items as item (item.index)}
      <button onclick={() => open(item)} disabled={!(item.attribute & 0b110)}><Icon name={item.attribute & 0b10 ? 'folder' : 'note'} /><span dir="auto">{item.text}</span></button>
    {/each}
  </div>
  {#if loading}<p class="hint">Asking the receiver…</p>
  {:else if failed}<p class="hint">The receiver did not send a list.</p><button class="chip" onclick={() => load()}>Try again</button>
  {:else if !items.length}<p class="hint">Nothing here. {input === 'usb' ? 'Plug a USB drive into the receiver.' : ''}</p>
  {:else if items.length < menu.max_line}<button class="chip" onclick={() => load(false)}>Show more</button>{/if}
</Sheet>

<style>
  .list { display: grid; }
  .list button { display: flex; align-items: center; gap: 12px; min-height: 44px; text-align: start; border-radius: 8px; padding: 0 8px; min-width: 0; }
  .list button:hover { background: var(--raised); }
  .list span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
</style>
