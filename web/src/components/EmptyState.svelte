<script lang="ts">
  import Icon from './Icon.svelte';
  import Mark from './Mark.svelte';
</script>

<div class="empty">
  <Mark size={44} />
  <h1>Read your containers in real time</h1>
  <p class="lede">
    Choose a container from the list to follow its output. Logs stream straight from the
    runtime, and nothing is written to disk.
  </p>
  <ul class="legend" aria-label="Severity rail legend">
    <li><span class="rail error"></span>error</li>
    <li><span class="rail warn"></span>warning</li>
    <li><span class="rail debug"></span>debug</li>
    <li><span class="rail stderr"></span>stderr</li>
  </ul>
  <p class="hint"><Icon name="terminal" size={14} /> The rail on the left of each line marks severity.</p>
</div>

<style>
  .empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 4px;
    flex: 1;
    min-height: 0;
    padding: 32px 20px;
    text-align: center;
  }

  h1 {
    margin: 14px 0 0;
    font-size: var(--text-xl);
    font-weight: 600;
    color: var(--text-strong);
    letter-spacing: -0.01em;
  }

  .lede {
    max-width: 44ch;
    margin: 6px 0 0;
    color: var(--muted);
    font-size: var(--text-md);
    line-height: 1.55;
  }

  .legend {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 6px 18px;
    margin: 22px 0 0;
    padding: 12px 18px;
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    background: var(--surface);
    list-style: none;
  }

  .legend li {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    color: var(--muted);
    font-size: var(--text-sm);
  }

  .rail {
    width: var(--rail-w);
    height: 13px;
    border-radius: 2px;
    flex: none;
  }

  .rail.error {
    background: var(--error);
  }

  .rail.warn {
    background: var(--warn);
  }

  .rail.debug {
    background: var(--debug);
  }

  .rail.stderr {
    background: var(--stderr-stripes);
  }

  .hint {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    margin: 18px 0 0;
    color: var(--muted-dim);
    font-size: var(--text-sm);
  }

  @media (forced-colors: active) {
    .rail.error,
    .rail.warn,
    .rail.debug {
      background: CanvasText;
    }

    .rail.stderr {
      background: none;
      border-left: 3px dashed CanvasText;
    }
  }
</style>
