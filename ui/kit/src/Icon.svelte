<script lang="ts" module>
  // Stroke icons used across the designs (24×24 grid, round caps).
  export const icons = {
    menu: 'M4 7h16M4 12h16M4 17h16',
    close: 'M6 6l12 12M18 6L6 18',
    search: 'M11 4a7 7 0 1 0 0 14a7 7 0 1 0 0-14M20 20l-4-4',
    play: 'M7 4.5v15l12-7.5z',
    pause: 'M8 5v14M16 5v14',
    next: 'M5 5l10 7-10 7zM19 5v14',
    previous: 'M19 5L9 12l10 7zM5 5v14',
    plus: 'M12 5v14M5 12h14',
    check: 'M5 12.5l4.5 4.5L19 7',
    minus: 'M5 12h14',
    speaker: 'M7 3h10a1 1 0 0 1 1 1v16a1 1 0 0 1-1 1H7a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1zM12 11a3 3 0 1 0 0 6a3 3 0 1 0 0-6M12 6.5v.01',
    tv: 'M3 5h18v11H3zM8 20h8M12 16v4',
    server: 'M4 4h16v6H4zM4 14h16v6H4zM8 7h.01M8 17h.01',
    chat: 'M5 5h14a1 1 0 0 1 1 1v9a1 1 0 0 1-1 1h-8l-4 3v-3H5a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1zM9 10.5h.01M15 10.5h.01',
    stream: 'M12 3a9 9 0 1 0 0 18a9 9 0 1 0 0-18M10 8.5v7l6-3.5z',
    shuffle: 'M3 7h4l10 10h4M3 17h4l3-3M14 10l3-3h4M18 4l3 3-3 3M18 14l3 3-3 3',
    repeat: 'M4 11V9a2 2 0 0 1 2-2h13M16 4l3 3-3 3M20 13v2a2 2 0 0 1-2 2H5M8 20l-3-3 3-3',
    'repeat-one': 'M4 11V9a2 2 0 0 1 2-2h13M16 4l3 3-3 3M20 13v2a2 2 0 0 1-2 2H5M8 20l-3-3 3-3M11.5 10.5l1-.5v4',
    cast: 'M3 8V6a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2h-5M3 12a8 8 0 0 1 8 8M3 16a4 4 0 0 1 4 4M3 20h.01',
    filter: 'M3 5h18l-7 8.5V19l-4 2v-7.5L3 5Z',
    incognito: 'M3 11h18M6 11l1.5-5.5h9L18 11M7.5 13.5a2.5 2.5 0 1 0 0 5a2.5 2.5 0 1 0 0-5M16.5 13.5a2.5 2.5 0 1 0 0 5a2.5 2.5 0 1 0 0-5M10 16h4',
    globe: 'M12 3a9 9 0 1 0 0 18a9 9 0 1 0 0-18M3 12h18M12 3c2.5 2.6 3.8 5.6 3.8 9s-1.3 6.4-3.8 9c-2.5-2.6-3.8-5.6-3.8-9s1.3-6.4 3.8-9',
  } as const
  export type IconName = keyof typeof icons
</script>

<script lang="ts">
  let { name, size = 18, stroke = 2.2 }: { name: IconName, size?: number, stroke?: number } = $props()
</script>

<svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor"
  stroke-width={stroke} stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
  <path d={icons[name]} />
</svg>
