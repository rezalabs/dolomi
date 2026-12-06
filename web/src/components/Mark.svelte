<script lang="ts">
  let { size = 24 }: { size?: number } = $props();
</script>

<svg
  class="mark"
  viewBox="0 0 28 28"
  width={size}
  height={size}
  aria-hidden="true"
  focusable="false"
>
  <rect class="rail" x="3" y="5.5" width="2" height="17" rx="1" />
  <rect class="bar" x="8" y="5.5" width="17" height="3.2" rx="1.6" />
  <rect class="bar-accent" x="8" y="12.4" width="11" height="3.2" rx="1.6" />
  <rect class="bar" x="8" y="19.3" width="14" height="3.2" rx="1.6" />
</svg>

<style>
  .mark {
    display: block;
    flex: none;
  }

  .rail,
  .bar-accent {
    fill: var(--accent);
  }

  .bar {
    fill: var(--text);
    opacity: 0.85;
  }
</style>
