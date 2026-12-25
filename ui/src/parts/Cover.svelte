<script lang="ts">
  import Icon from './Icon.svelte';
  let { url = '', seed = '', icon = 'note', hue }: { url?: string; seed?: string; icon?: string; hue?: number } = $props();
  let broken = $state('');
  // Tracks without artwork get a colour of their own, always the same one.
  const own = $derived(hue ?? [...seed].reduce((h, c) => (h * 31 + c.codePointAt(0)!) % 360, 7));
</script>

<div class="cover" style:--h={own}>
  {#if url && broken !== url}<img src={url} alt="" loading="lazy" onerror={() => (broken = url)} />{:else}<Icon name={icon} size={24} />{/if}
</div>

<style>
  .cover { width: 100%; aspect-ratio: 1; border-radius: inherit; overflow: hidden; display: grid; place-items: center; color: rgb(255 255 255 / .92); background: linear-gradient(145deg, oklch(0.66 0.14 var(--h)), oklch(0.4 0.11 calc(var(--h) + 45))); }
  .cover :global(svg) { width: 38%; height: 38%; stroke-width: 1.4; }
  img { width: 100%; height: 100%; object-fit: cover; }
</style>
