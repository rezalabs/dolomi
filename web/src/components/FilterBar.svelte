<script lang="ts">
  import Icon from './Icon.svelte';

  let {
    search = $bindable(''),
    regex = $bindable(false),
    caseSensitive = $bindable(false),
    stdout = $bindable(true),
    stderr = $bindable(true),
    error = null,
  }: {
    search?: string;
    regex?: boolean;
    caseSensitive?: boolean;
    stdout?: boolean;
    stderr?: boolean;
    error?: string | null;
  } = $props();
</script>

<div class="filters">
  <div class="search" class:invalid={error !== null}>
    <Icon name="search" size={14} />
    <input
      class="field"
      type="search"
      placeholder="Search this container's logs"
      aria-label="Search logs"
      aria-invalid={error !== null ? 'true' : 'false'}
      aria-describedby={error !== null ? 'log-search-error' : undefined}
      bind:value={search}
    />
    {#if search}
      <button class="icon-btn clear" aria-label="Clear the search" onclick={() => (search = '')}>
        <Icon name="close" size={13} />
      </button>
    {/if}
  </div>

  {#if error}
    <span class="error" id="log-search-error" role="alert" title={error}>{error}</span>
  {/if}

  <div class="modes" role="group" aria-label="Search modes">
    <button
      class="icon-btn"
      aria-pressed={regex}
      aria-label="Match with a regular expression"
      title="Regular expression"
      onclick={() => (regex = !regex)}
    >
      <span class="glyph">.*</span>
    </button>
    <button
      class="icon-btn"
      aria-pressed={caseSensitive}
      aria-label="Match case"
      title="Match case"
      onclick={() => (caseSensitive = !caseSensitive)}
    >
      <span class="glyph">Aa</span>
    </button>
  </div>

  <div class="streams" role="group" aria-label="Streams to show">
    <button class="chip" aria-pressed={stdout} onclick={() => (stdout = !stdout)}>stdout</button>
    <button class="chip" aria-pressed={stderr} onclick={() => (stderr = !stderr)}>stderr</button>
  </div>
</div>

<style>
  .filters {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
    padding: 6px 8px;
    border-bottom: 1px solid var(--border);
    background: var(--bg-elev);
    flex: none;
  }

  .search {
    display: flex;
    align-items: center;
    gap: 6px;
    flex: 1 1 220px;
    min-width: 120px;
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

  .search.invalid {
    border-color: var(--error);
  }

  .search .field {
    border: none;
    background: transparent;
    padding-left: 0;
    height: 26px;
  }

  .search .field:focus {
    outline: none;
    border: none;
    box-shadow: none;
  }

  .clear {
    width: 22px;
    height: 22px;
    margin-right: 2px;
  }

  .modes,
  .streams {
    display: flex;
    align-items: center;
    gap: 2px;
    flex: none;
  }

  .glyph {
    font-family: var(--font-mono);
    font-size: 12px;
    font-weight: 700;
    letter-spacing: -0.02em;
  }

  .chip {
    height: 26px;
    padding: 0 8px;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    background: var(--surface);
    color: var(--muted);
    font-size: var(--text-xs);
    font-weight: 600;
    letter-spacing: 0.05em;
    text-transform: uppercase;
    cursor: pointer;
    transition: background var(--dur) var(--ease), color var(--dur) var(--ease);
  }

  .chip:hover {
    background: var(--surface-2);
    color: var(--text);
  }

  .chip[aria-pressed='true'] {
    background: var(--accent-soft);
    border-color: var(--accent-line);
    color: var(--accent);
  }

  .error {
    flex: 0 1 auto;
    max-width: 100%;
    overflow: hidden;
    color: var(--error);
    font-size: var(--text-xs);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  @media (forced-colors: active) {
    .chip[aria-pressed='true'] {
      border-color: Highlight;
      text-decoration: underline;
    }
  }
</style>
