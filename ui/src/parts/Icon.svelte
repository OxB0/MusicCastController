<script lang="ts">
  let { name, size = 20 }: { name: string; size?: number } = $props();
  const paths: Record<string, string> = {
    power: 'M12 3v9M6.6 6.6a8 8 0 1 0 10.8 0',
    play: 'M8 5v14l11-7z', pause: 'M8 5v14M16 5v14', next: 'M6 5l9 7-9 7zM18 5v14', previous: 'M18 5l-9 7 9 7zM6 5v14',
    shuffle: 'M3 7h4l10 10h4M3 17h4l3-3M14 10l3-3h4M18 4l3 3-3 3M18 14l3 3-3 3', repeat: 'M4 11V9a3 3 0 0 1 3-3h13M17 3l3 3-3 3M20 13v2a3 3 0 0 1-3 3H4M7 21l-3-3 3-3',
    volume: 'M4 9v6h4l5 4V5L8 9zM16 9a4 4 0 0 1 0 6M18.5 6.5a8 8 0 0 1 0 11', mute: 'M4 9v6h4l5 4V5L8 9zM17 9l5 6M22 9l-5 6',
    link: 'M10 14a4 4 0 0 0 6 .4l3-3a4 4 0 0 0-5.7-5.7L12 7M14 10a4 4 0 0 0-6-.4l-3 3a4 4 0 0 0 5.7 5.7L12 17',
    cast: 'M3 5h18v12h-5M3 5v3M3 12a7 7 0 0 1 7 7M3 16a3 3 0 0 1 3 3', computer: 'M4 5h16v10H4zM2 19h20',
    tune: 'M4 7h9M17 7h3M4 17h3M11 17h9M15 4.5v5M9 14.5v5', remote: 'M8 2h8v20H8zM12 7v.01M12 11v4M10 13h4',
    timer: 'M12 8v5l3 2M9 2h6M12 21a8 8 0 1 0 0-16 8 8 0 0 0 0 16', settings: 'M12 2.8l8 4.6v9.2l-8 4.6-8-4.6V7.4zM12 15.2a3.2 3.2 0 1 0 0-6.4 3.2 3.2 0 0 0 0 6.4',
    sun: 'M12 16a4 4 0 1 0 0-8 4 4 0 0 0 0 8M12 2v2M12 20v2M2 12h2M20 12h2M5 5l1.4 1.4M17.6 17.6L19 19M19 5l-1.4 1.4M6.4 17.6L5 19', moon: 'M20 14A8 8 0 1 1 10 4a6.5 6.5 0 0 0 10 10z',
    refresh: 'M20 11a8 8 0 1 0-2 6M20 5v6h-6', close: 'M6 6l12 12M18 6L6 18', back: 'M15 5l-7 7 7 7', forward: 'M9 5l7 7-7 7', up: 'M5 15l7-7 7 7', down: 'M5 9l7 7 7-7',
    speaker: 'M7 3h10v18H7zM12 17a3 3 0 1 0 0-6 3 3 0 0 0 0 6M12 7v.01',
    folder: 'M3 6h6l2 2h10v11H3z', note: 'M9 18V6l11-2v12M9 18a3 3 0 1 1-3-3 3 3 0 0 1 3 3M20 16a3 3 0 1 1-3-3 3 3 0 0 1 3 3', radio: 'M4 9h16v11H4zM7 9l10-6M8 14.5h.01M12 14h5',
    tv: 'M3 5h18v12H3zM8 21h8', plug: 'M9 3v5M15 3v5M6 8h12v3a6 6 0 0 1-12 0zM12 17v4', bluetooth: 'M7 8l10 8-5 4V4l5 4L7 16', usb: 'M12 21V4M9 7l3-3 3 3M12 17l-5-3v-3M12 15l5-3V9',
    routine: 'M12 3v4M12 17v4M4.5 7.5l3 2M16.5 14.5l3 2M4.5 16.5l3-2M16.5 9.5l3-2M12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6', plus: 'M12 5v14M5 12h14', trash: 'M5 7h14M10 7V4h4v3M7 7l1 13h8l1-13', heart: 'M12 20S4 15 4 9a4 4 0 0 1 8-1 4 4 0 0 1 8 1c0 6-8 11-8 11z', edit: 'M4 20l1-4L16 5l3 3L8 19z',
  };
  const solid = $derived(name === 'play' || name === 'next' || name === 'previous');
</script>

<svg width={size} height={size} viewBox="0 0 24 24" fill={solid ? 'currentColor' : 'none'} stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d={paths[name] ?? ''} /></svg>
