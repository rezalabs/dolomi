<script lang="ts" module>
  export type IconName =
    | 'menu'
    | 'search'
    | 'close'
    | 'download'
    | 'sun'
    | 'moon'
    | 'logout'
    | 'play'
    | 'pause'
    | 'trash'
    | 'alert'
    | 'terminal'
    | 'arrow-down';

  const ICONS: Record<IconName, string[]> = {
    menu: ['M4 7h16', 'M4 12h16', 'M4 17h16'],
    search: ['M11 4.5a6.5 6.5 0 1 1 0 13 6.5 6.5 0 0 1 0-13Z', 'M16 16l4.5 4.5'],
    close: ['M6 6l12 12', 'M18 6L6 18'],
    download: ['M12 3.5v11', 'M7.5 10.5 12 15l4.5-4.5', 'M4.5 20h15'],
    sun: [
      'M12 7.5a4.5 4.5 0 1 0 0 9 4.5 4.5 0 0 0 0-9Z',
      'M12 2.5V5',
      'M12 19v2.5',
      'M2.5 12H5',
      'M19 12h2.5',
      'M5.2 5.2l1.7 1.7',
      'M17.1 17.1l1.7 1.7',
      'M5.2 18.8l1.7-1.7',
      'M17.1 6.9l1.7-1.7',
    ],
    moon: ['M20.5 14.6A8.6 8.6 0 0 1 9.4 3.5a8.6 8.6 0 1 0 11.1 11.1Z'],
    logout: [
      'M15 4h3a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2h-3',
      'M9.5 12H20',
      'M9.5 12l3.2-3.2',
      'M9.5 12l3.2 3.2',
    ],
    play: ['M8.5 5.4 18 12l-9.5 6.6V5.4Z'],
    pause: ['M9.5 5.5v13', 'M14.5 5.5v13'],
    trash: [
      'M4.5 7h15',
      'M9.5 7V5.4A1.4 1.4 0 0 1 10.9 4h2.2a1.4 1.4 0 0 1 1.4 1.4V7',
      'M6.6 7l.8 12a1.5 1.5 0 0 0 1.5 1.4h6.2a1.5 1.5 0 0 0 1.5-1.4l.8-12',
    ],
    alert: [
      'M12 9.5v4',
      'M12 16.8h.01',
      'M10.3 4.4 3 17.1a1.8 1.8 0 0 0 1.6 2.7h14.8a1.8 1.8 0 0 0 1.6-2.7L13.7 4.4a1.9 1.9 0 0 0-3.4 0Z',
    ],
    terminal: ['M5 7.5 9.5 12 5 16.5', 'M13 16.5h6'],
    'arrow-down': ['M12 4.5v14', 'M6.5 13 12 18.5 17.5 13'],
  };
</script>

<script lang="ts">
  let {
    name,
    size = 16,
    stroke = 1.7,
  }: { name: IconName; size?: number; stroke?: number } = $props();
</script>

<svg
  viewBox="0 0 24 24"
  width={size}
  height={size}
  fill="none"
  stroke="currentColor"
  stroke-width={stroke}
  stroke-linecap="round"
  stroke-linejoin="round"
  aria-hidden="true"
  focusable="false"
>
  {#each ICONS[name] as path}
    <path d={path} />
  {/each}
</svg>
