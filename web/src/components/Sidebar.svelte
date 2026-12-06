<script lang="ts">
  import { app } from '../lib/store.svelte';
  import ContainerRow from './ContainerRow.svelte';
  import Icon from './Icon.svelte';

  let query = $state('');

  const needle = $derived(query.trim().toLowerCase());

  const filtered = $derived.by(() => {
    const rank = (state: string) => (state === 'running' ? 0 : state === 'restarting' ? 1 : 2);
    const list = app.containers
      .filter((container) => {
        if (needle === '') return true;
        const haystack = `${container.name} ${container.image} ${container.status} ${Object.values(
          container.labels,
        ).join(' ')}`.toLowerCase();
        return haystack.includes(needle);
      })
      .slice()
      .sort((a, b) => {
        const byRank = rank(a.state) - rank(b.state);
        return byRank !== 0 ? byRank : a.name.localeCompare(b.name);
      });
    return list;
  });

  const runningCount = $derived(app.containers.filter((container) => container.state === 'running').length);
</script>

<aside id="container-sidebar" class="sidebar" class:open={app.sidebarOpen} aria-label="Containers">
  <div class="head">
    <span class="micro">Containers</span>
    <span class="count">{runningCount} running · {app.containers.length} total</span>
  </div>

  <div class="search">
    <Icon name="search" size={14} />
    <input
      class="field"
      type="search"
      placeholder="Filter by name, image, project"
      aria-label="Filter containers"
      bind:value={query}
    />
    {#if query}
      <button class="icon-btn clear" aria-label="Clear the filter" onclick={() => (query = '')}>
        <Icon name="close" size={14} />
      </button>
    {/if}
  </div>

  <div class="list" role="list">
    {#each filtered as container (container.id)}
      <div role="listitem">
        <ContainerRow {container} selected={app.panes.includes(container.id)} />
      </div>
    {/each}

    {#if filtered.length === 0}
      <p class="empty">
        {#if app.containers.length === 0}
          {#if app.containersEverConnected}
            No containers were reported by the runtime. Start a container and it will appear here.
          {:else}
            Connecting to the container runtime…
          {/if}
        {:else}
          No container matches “{query}”.
        {/if}
      </p>
    {/if}
  </div>
</aside>

<style>
  .sidebar {
    display: flex;
    flex-direction: column;
    width: var(--sidebar-w);
    flex: none;
    border-right: 1px solid var(--border);
    background: var(--bg-elev);
    min-height: 0;
  }

  .head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 8px;
    padding: 12px 12px 8px;
  }

  .count {
    font-size: var(--text-xs);
    color: var(--muted-dim);
    white-space: nowrap;
  }

  .search {
    display: flex;
    align-items: center;
    gap: 6px;
    margin: 0 10px 8px;
    padding-left: 8px;
    border: 1px solid var(--border-control);
    border-radius: var(--radius);
    background: var(--surface);
    color: var(--muted);
  }

  .search:focus-within {
    outline: 2px solid transparent;
    border-color: var(--accent);
    box-shadow: 0 0 0 2px var(--accent-soft);
  }

  .search .field {
    border: none;
    background: transparent;
    padding-left: 0;
    height: 28px;
  }

  .search .field:focus {
    outline: none;
    box-shadow: none;
    border: none;
  }

  .clear {
    width: 24px;
    height: 24px;
    margin-right: 2px;
  }

  .list {
    flex: 1;
    overflow-y: auto;
    overflow-x: hidden;
    padding-bottom: 12px;
    min-height: 0;
  }

  .empty {
    margin: 16px 14px;
    color: var(--muted);
    font-size: var(--text-sm);
  }

  @media (max-width: 780px) {
    .sidebar {
      position: absolute;
      inset: 0 auto 0 0;
      z-index: 30;
      width: min(320px, 86vw);
      transform: translateX(-100%);
      /* Hidden from the tab order and assistive technology while off-canvas. */
      visibility: hidden;
      transition: transform var(--dur-slow) var(--ease),
        visibility 0s linear var(--dur-slow);
      box-shadow: var(--shadow);
    }

    .sidebar.open {
      transform: translateX(0);
      visibility: visible;
      transition: transform var(--dur-slow) var(--ease);
    }
  }
</style>
