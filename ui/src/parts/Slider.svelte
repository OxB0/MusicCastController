<script lang="ts">
  type Props = { value: number; min?: number; max?: number; step?: number; label: string; text?: string; disabled?: boolean; oninput?: (v: number) => void; onchange?: (v: number) => void };
  let { value, min = 0, max = 100, step = 1, label, text, disabled = false, oninput, onchange }: Props = $props();
  // Follows the thumb while dragging, and the real value otherwise.
  let live = $derived(value);
</script>

<input type="range" {min} {max} {step} {disabled} value={live} aria-label={label} aria-valuetext={text} style:--fill="{((live - min) / (max - min || 1)) * 100}%"
  oninput={(e) => { live = Number(e.currentTarget.value); oninput?.(live); }} onchange={(e) => onchange?.(Number(e.currentTarget.value))} />
