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
    icq: 'M9 5a3 3 0 0 1 6 0 3.1 3.1 0 0 1 4.2 4.2 3 3 0 0 1 0 5.6A3.1 3.1 0 0 1 15 19a3 3 0 0 1-6 0 3.1 3.1 0 0 1-4.2-4.2 3 3 0 0 1 0-5.6A3.1 3.1 0 0 1 9 5Z',
    contacts: 'M9 4a3 3 0 1 0 0 6 3 3 0 0 0 0-6M2 19v-1a7 5 0 0 1 14 0v1M16 4a3 3 0 0 1 0 6M18 13a5 5 0 0 1 4 5v1',
    photos: 'M3 4h18v16H3zM3 16l5-5 4 4 4-4 5 5M15 8h.01',
    folder: 'M2 5h8l2 3h10v12H2z',
    boards: 'M3 4h18v16H3zM7 9h10M7 14h6',
    chat: 'M5 5h14a1 1 0 0 1 1 1v9a1 1 0 0 1-1 1h-8l-4 3v-3H5a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1zM9 10.5h.01M15 10.5h.01',
    stream: 'M12 3a9 9 0 1 0 0 18a9 9 0 1 0 0-18M10 8.5v7l6-3.5z',
    shuffle: 'M3 7h4l10 10h4M3 17h4l3-3M14 10l3-3h4M18 4l3 3-3 3M18 14l3 3-3 3',
    repeat: 'M4 11V9a2 2 0 0 1 2-2h13M16 4l3 3-3 3M20 13v2a2 2 0 0 1-2 2H5M8 20l-3-3 3-3',
    'repeat-one': 'M4 11V9a2 2 0 0 1 2-2h13M16 4l3 3-3 3M20 13v2a2 2 0 0 1-2 2H5M8 20l-3-3 3-3M11.5 10.5l1-.5v4',
    cast: 'M3 8V6a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2h-5M3 12a8 8 0 0 1 8 8M3 16a4 4 0 0 1 4 4M3 20h.01',
    filter: 'M3 5h18l-7 8.5V19l-4 2v-7.5L3 5Z',
    incognito: 'M3 11h18M6 11l1.5-5.5h9L18 11M7.5 13.5a2.5 2.5 0 1 0 0 5a2.5 2.5 0 1 0 0-5M16.5 13.5a2.5 2.5 0 1 0 0 5a2.5 2.5 0 1 0 0-5M10 16h4',
    // Menu (issue 360). library is the record; genius the brain.
    music: 'M9 18V5l12-2v13M9 18a3 3 0 1 1-6 0 3 3 0 0 1 6 0zm12-2a3 3 0 1 1-6 0 3 3 0 0 1 6 0z',
    library: 'M12 3a9 9 0 1 1 0 18 9 9 0 0 1 0-18zM6.4 10a6 6 0 0 1 3.6-3.7M17.6 14a6 6 0 0 1-3.6 3.7M12 9a3 3 0 1 1 0 6 3 3 0 0 1 0-6zM12.6 10.3l-1.4 1.8h1.6l-1.4 1.8',
    dj: 'M3 10v4M7 6v12M11 9v6M15 4v16M19 8v8',
    mic: 'M12 2a3 3 0 0 0-3 3v6a3 3 0 0 0 6 0V5a3 3 0 0 0-3-3zM19 11a7 7 0 0 1-14 0M12 18v4',
    remote: 'M9 6h6a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H9a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2zM8.5 3.5a5 5 0 0 1 7 0',
    book: 'M4 4h6a3 3 0 0 1 2 1 3 3 0 0 1 2-1h6v15h-6a3 3 0 0 0-2 1 3 3 0 0 0-2-1H4z',
    download: 'M12 4v11M7 10l5 5 5-5M5 20h14',
    lab: 'M9 3h6M10 3v6L5 19a1.5 1.5 0 0 0 1.3 2h11.4a1.5 1.5 0 0 0 1.3-2L14 9V3',
    podcast: 'M8.5 14.5a5 5 0 1 1 7 0M5.6 17.4a9 9 0 1 1 12.8 0M12 10.5v.01',
    puzzle: 'M10 3h4v3a2 2 0 1 0 4 0V3h3v7h-3a2 2 0 1 0 0 4h3v7h-7v-3a2 2 0 1 0-4 0v3H3v-7h3a2 2 0 1 0 0-4H3V3z',
    settings: 'M12 9a3 3 0 1 1 0 6 3 3 0 0 1 0-6zM12 2.5v3M12 18.5v3M2.5 12h3M18.5 12h3M5.3 5.3l2.1 2.1M16.6 16.6l2.1 2.1M5.3 18.7l2.1-2.1M16.6 7.4l2.1-2.1',
    genius: 'M12 3.6c-1.4-1.1-3.6-.6-4.1 1.3-2.2.2-3.7 2.1-3.3 4.2-1.4 1-1.6 3.1-.4 4.3-.4 2 1 3.9 3 4 .6 1.9 2.9 3 4.8 2M12 3.6c1.4-1.1 3.6-.6 4.1 1.3 2.2.2 3.7 2.1 3.3 4.2 1.4 1 1.6 3.1.4 4.3.4 2-1 3.9-3 4-.6 1.9-2.9 3-4.8 2M12 3.6v15.8M7.3 8.8c.6-.9 1.5-1.3 2.4-1.3M16.7 8.8c-.6-.9-1.5-1.3-2.4-1.3M7.6 15.2c.5.9 1.4 1.4 2.4 1.4M16.4 15.2c-.5.9-1.4 1.4-2.4 1.4M5.4 12.2h2.2M18.6 12.2h-2.2',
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
  {#if name === 'icq'}<path d="M14 5 7.5 13h4L10 19l6.5-8h-4Z" fill="currentColor" stroke="none" />{/if}
</svg>
