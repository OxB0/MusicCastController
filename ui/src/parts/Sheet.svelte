<script lang="ts">
  import type { Snippet } from 'svelte';
  import Icon from './Icon.svelte';
  let { title, onclose, children }: { title: string; onclose: () => void; children: Snippet } = $props();
  let dialog: HTMLDialogElement;
  $effect(() => { dialog.showModal(); });
</script>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
<dialog bind:this={dialog} {onclose} onclick={(e) => e.target === dialog && dialog.close()} aria-label={title}>
  <header><h2 dir="auto">{title}</h2><button class="icon" aria-label="Close" onclick={() => dialog.close()}><Icon name="close" /></button></header>
  <div class="body">{@render children()}</div>
</dialog>

<style>
  dialog { width: min(520px, calc(100vw - 24px)); max-height: min(760px, calc(100dvh - 32px)); padding: 0; border: 0; border-radius: 26px; background: var(--panel); color: var(--text); margin: auto; overflow: hidden; }
  dialog[open] { display: flex; flex-direction: column; }
  dialog::backdrop { background: rgb(0 0 0 / .6); }
  header { display: flex; align-items: center; justify-content: space-between; padding: 20px 16px 10px 26px; }
  h2 { font-size: 21px; font-weight: 600; }
  .body { padding: 4px 26px 26px; overflow-y: auto; display: grid; gap: 14px; align-content: start; }
</style>
