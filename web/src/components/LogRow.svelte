<script lang="ts">
  import type { ActiveFilter } from '../lib/filter';
  import type { LogLine } from '../lib/api';
  import { highlight } from '../lib/filter';
  import { formatTimestamp } from '../lib/format';
  import { severityOf } from '../lib/severity';

  let {
    line,
    filter,
    rowHeight,
  }: { line: LogLine; filter: ActiveFilter; rowHeight: number } = $props();

  const severity = $derived(severityOf(line.msg));
  const spine = $derived(severity !== 'none' ? severity : line.stream === 'stderr' ? 'stderr' : 'none');
  const segments = $derived(highlight(line.msg, filter));
  const time = $derived(formatTimestamp(line.ts));
</script>

<div
  class="row"
  style={`height:${rowHeight}px`}
  data-spine={spine}
  data-stream={line.stream}
  title={line.msg}
>
  <span class="spine" aria-hidden="true"></span>
  <span class="time">{time}</span>
  <span class="msg"
    >{#each segments as segment, index (index)}<span class:hit={segment.hit}>{segment.text}</span
      >{/each}</span
  >
</div>

<style>
  .row {
    display: grid;
    grid-template-columns: var(--rail-w) 84px minmax(0, max-content);
    align-items: center;
    gap: 8px;
    width: max-content;
    min-width: 100%;
    padding-right: 12px;
    font-family: var(--font-mono);
    font-size: 12.5px;
    line-height: var(--row-h);
    white-space: pre;
    user-select: text;
  }

  .row:nth-child(even) {
    background: var(--row-alt);
  }

  .row:hover {
    background: var(--surface-2);
  }

  .spine {
    align-self: stretch;
    background: transparent;
  }

  [data-spine='error'] .spine {
    background: var(--error);
  }

  [data-spine='warn'] .spine {
    background: var(--warn);
  }

  [data-spine='debug'] .spine {
    background: var(--debug);
  }

  [data-spine='stderr'] .spine {
    background: var(--stderr-stripes);
  }

  .time {
    color: var(--muted-dim);
    font-variant-numeric: tabular-nums;
    user-select: none;
  }

  .msg {
    color: var(--text);
  }

  [data-stream='stderr'] .msg {
    color: color-mix(in srgb, var(--text) 82%, var(--stderr));
  }

  .hit {
    background: var(--hit);
    border-radius: 2px;
    color: var(--text-strong);
  }

  /* Forced colors drops gradients, so the stderr rail becomes a dashed border
     and the other rails share one system color. */
  @media (forced-colors: active) {
    [data-spine='error'] .spine,
    [data-spine='warn'] .spine,
    [data-spine='debug'] .spine {
      background: CanvasText;
    }

    [data-spine='stderr'] .spine {
      background: none;
      border-left: 3px dashed CanvasText;
    }

    .hit {
      outline: 1px solid CanvasText;
    }
  }
</style>
