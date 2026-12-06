<script lang="ts">
  import type { Container } from '../lib/api';
  import { app } from '../lib/store.svelte';
  import Icon from './Icon.svelte';
  import StatMeter from './StatMeter.svelte';

  let {
    container,
    selected,
  }: { container: Container; selected: boolean } = $props();

  const stat = $derived(app.stats[container.id]);
  const running = $derived(container.state === 'running');
  const project = $derived(container.labels['com.docker.compose.project'] ?? null);
  const service = $derived(container.labels['com.docker.compose.service'] ?? null);
  const subtitle = $derived(project ? (service ? `${project} / ${service}` : project) : container.image);
</script>

<button
  class="row"
  class:selected
  aria-current={selected ? 'true' : undefined}
  onclick={() => app.openPane(container.id)}
  title={`${container.name}\n${container.image}\n${container.status}`}
>
  <span class="dot" data-state={container.state}></span>

  <span class="text">
    <span class="name">{container.name}</span>
    <span class="sub">{subtitle}</span>
  </span>

  {#if running && stat}
    <span class="gauges">
      <StatMeter label="CPU" value={stat.cpu_percent} />
      <StatMeter label="Memory" value={stat.mem_percent} />
    </span>
  {:else if selected}
    <Icon name="terminal" size={14} />
  {/if}
</button>

<style>
  .row {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr) auto;
    align-items: center;
    gap: 9px;
    width: 100%;
    padding: 7px 12px 7px 11px;
    border: none;
    border-left: 2px solid transparent;
    background: transparent;
    text-align: left;
    cursor: pointer;
    user-select: none;
    transition: background var(--dur) var(--ease);
  }

  .row:hover {
    background: var(--surface);
  }

  .row.selected {
    background: var(--surface);
    border-left-color: var(--accent);
  }

  .text {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  .name {
    font-size: var(--text-base);
    color: var(--text-strong);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .sub {
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    color: var(--muted-dim);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .gauges {
    display: flex;
    flex-direction: column;
    align-items: flex-end;
    gap: 3px;
  }

  /* Forced colors paints every transparent border, so only the selected row
     keeps a visible marker. */
  @media (forced-colors: active) {
    .row {
      border-left-color: Canvas;
    }

    .row.selected {
      border-left-color: Highlight;
    }
  }
</style>
