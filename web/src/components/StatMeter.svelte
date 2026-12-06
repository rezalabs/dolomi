<script lang="ts">
  let { label, value }: { label: string; value: number } = $props();

  const clamped = $derived(Math.max(0, Math.min(100, value)));
  const level = $derived(value >= 92 ? 'error' : value >= 78 ? 'warn' : 'accent');
  const text = $derived(
    value >= 10
      ? `${Math.round(value)}%`
      : value >= 1
        ? `${value.toFixed(1)}%`
        : value > 0.05
          ? `${value.toFixed(2)}%`
          : value > 0
            ? '<0.1%'
            : '0%',
  );
</script>

<span class="meter" role="img" aria-label={`${label} ${text}`} title={`${label} ${text}`}>
  <span class="track">
    <span class="fill" style={`width:${clamped}%`} data-level={level}></span>
  </span>
  <span class="val">{text}</span>
</span>

<style>
  .meter {
    display: flex;
    align-items: center;
    gap: 5px;
  }

  .track {
    display: block;
    width: 26px;
    height: 4px;
    border-radius: 2px;
    background: var(--surface-3);
    overflow: hidden;
  }

  .fill {
    display: block;
    height: 100%;
    border-radius: 2px;
    background: var(--accent);
    transition: width var(--dur-slow) var(--ease), background var(--dur) var(--ease);
  }

  .fill[data-level='warn'] {
    background: var(--warn);
  }

  .fill[data-level='error'] {
    background: var(--error);
  }

  .val {
    min-width: 30px;
    text-align: right;
    font-family: var(--font-mono);
    font-size: 9.5px;
    font-variant-numeric: tabular-nums;
    color: var(--muted);
  }

  /* Forced colors flattens both the track and the fill to the page color, so
     the track gets an outline and the fill a system color. */
  @media (forced-colors: active) {
    .track {
      background: Canvas;
      outline: 1px solid CanvasText;
    }

    .fill,
    .fill[data-level='warn'],
    .fill[data-level='error'] {
      background: Highlight;
    }
  }
</style>
