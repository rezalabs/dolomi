<script lang="ts">
  import type { LogLine } from '../lib/api';
  import type { ActiveFilter } from '../lib/filter';
  import LogRow from './LogRow.svelte';

  const ROW_H = 22;
  const OVERSCAN = 10;

  let {
    lines,
    follow = $bindable(true),
    filter,
    emptyText,
  }: {
    lines: LogLine[];
    follow?: boolean;
    filter: ActiveFilter;
    emptyText: string;
  } = $props();

  let viewport = $state<HTMLDivElement | null>(null);
  let height = $state(0);
  let scrollTop = $state(0);

  const total = $derived(lines.length);
  const start = $derived(Math.max(0, Math.floor(scrollTop / ROW_H) - OVERSCAN));
  const viewportRows = $derived(Math.max(1, Math.ceil(height / ROW_H)) + OVERSCAN * 2);
  const end = $derived(Math.min(total, start + viewportRows));
  const visible = $derived(lines.slice(start, end));

  $effect(() => {
    const element = viewport;
    if (!element) return;
    height = element.clientHeight;
    const observer = new ResizeObserver((entries) => {
      for (const entry of entries) height = entry.contentRect.height;
    });
    observer.observe(element);
    return () => observer.disconnect();
  });

  // Keep the newest line in view while following.
  $effect(() => {
    const element = viewport;
    const count = total;
    if (!element || !follow || count === 0) return;
    element.scrollTop = element.scrollHeight;
    scrollTop = element.scrollTop;
  });

  function onScroll() {
    const element = viewport;
    if (!element) return;
    scrollTop = element.scrollTop;
    const atBottom = element.scrollHeight - element.scrollTop - element.clientHeight < ROW_H;
    if (atBottom !== follow) follow = atBottom;
  }
</script>

<!-- The log region must be focusable so keyboard users can scroll the stream.
     The rule does not account for scroll containers. -->
<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
<div
  class="viewport"
  bind:this={viewport}
  onscroll={onScroll}
  role="log"
  aria-label="Container logs"
  tabindex="0"
>
  {#if total === 0}
    <p class="placeholder">{emptyText}</p>
  {/if}

  <div class="spacer" style={`height:${total * ROW_H}px`}>
    <div class="window" style={`transform:translateY(${start * ROW_H}px)`}>
      {#each visible as line, index (start + index)}
        <LogRow {line} {filter} rowHeight={ROW_H} />
      {/each}
    </div>
  </div>
</div>

<style>
  .viewport {
    position: absolute;
    inset: 0;
    overflow: auto;
    background: var(--surface);
  }

  .spacer {
    position: relative;
    width: 100%;
  }

  .window {
    position: absolute;
    top: 0;
    left: 0;
    width: max-content;
    min-width: 100%;
  }

  .placeholder {
    position: absolute;
    top: 14px;
    left: 16px;
    margin: 0;
    color: var(--muted);
    font-size: var(--text-sm);
    /* A search quoted in this message must show its exact spacing. */
    white-space: pre-wrap;
    pointer-events: none;
  }
</style>
