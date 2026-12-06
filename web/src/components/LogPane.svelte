<script lang="ts">
  import {
    ApiError,
    api,
    logsDownloadUrl,
    streamLogs,
    type LogLine,
    type StreamHandle,
  } from '../lib/api';
  import { app } from '../lib/store.svelte';
  import { compileFilter, isValidRegex, type ActiveFilter } from '../lib/filter';
  import { formatBytes, formatCount, formatPercent } from '../lib/format';
  import FilterBar from './FilterBar.svelte';
  import Icon from './Icon.svelte';
  import LogView from './LogView.svelte';

  let { containerId }: { containerId: string } = $props();

  const MAX_LINES = 5000;
  const TAIL = 300;
  const DOWNLOAD_TAIL = 10_000;

  const container = $derived(app.container(containerId));
  const available = $derived(container !== undefined);
  const stat = $derived(app.stats[containerId]);
  const running = $derived(container?.state === 'running');
  const focused = $derived(app.focusedPane === containerId);

  let search = $state('');
  let regex = $state(false);
  let caseSensitive = $state(false);
  let stdout = $state(true);
  let stderr = $state(true);
  let live = $state(true);
  let follow = $state(true);

  let lines = $state<LogLine[]>([]);
  let dropped = $state(0);
  let streamProblem = $state<string | null>(null);
  let connecting = $state(false);
  /** A rejection from the server's regular-expression engine. */
  let serverFilterError = $state<string | null>(null);
  /** Lines removed by the last clear, kept so the clear can be undone. */
  let cleared = $state<{ lines: LogLine[]; dropped: number } | null>(null);

  // The query that produced the current buffer, and whether the stream was
  // live on the previous effect run. Together they distinguish a resume (keep
  // the buffer, request only new lines) from a query change (reload the tail).
  let loadedKey: string | null = null;
  let previousLive = true;

  // Debounce the committed search so typing does not reopen the stream per key.
  let appliedSearch = $state('');
  $effect(() => {
    const value = search;
    const timer = setTimeout(() => (appliedSearch = value), 220);
    return () => clearTimeout(timer);
  });

  const regexValid = $derived(!regex || appliedSearch === '' || isValidRegex(appliedSearch));
  const filterError = $derived(regexValid ? null : 'Invalid regular expression');
  const displayError = $derived(filterError ?? serverFilterError);
  const filter: ActiveFilter = $derived(compileFilter(appliedSearch, regex, caseSensitive));

  const queryKey = $derived(
    [
      appliedSearch,
      regex ? 1 : 0,
      caseSensitive ? 1 : 0,
      stdout ? 1 : 0,
      stderr ? 1 : 0,
    ].join('|'),
  );

  // Reopening the stream on a query change re-reads the tail with the filter
  // applied, so historical matches appear instead of only future ones. Resuming
  // after a pause keeps the buffer and asks for new lines only, so the output
  // already on screen is not discarded.
  $effect(() => {
    const key = queryKey;
    const enabled = live;
    const valid = regexValid;
    const authenticated = app.auth?.authenticated ?? false;
    const present = available;

    connecting = false;
    serverFilterError = null;

    if (!present || !enabled || !valid || !authenticated) {
      previousLive = enabled;
      if (!enabled || !present) streamProblem = null;
      return;
    }

    const resuming = !previousLive && loadedKey === key;
    previousLive = enabled;

    if (!resuming) {
      lines = [];
      dropped = 0;
      follow = true;
      cleared = null;
    }
    loadedKey = key;
    streamProblem = null;
    connecting = true;

    const pending: LogLine[] = [];
    let frame = 0;
    let cancelled = false;
    let validating = false;

    const flush = () => {
      frame = 0;
      if (pending.length === 0) return;
      const batch = pending.splice(0, pending.length);
      lines.push(...batch);
      const overflow = lines.length - MAX_LINES;
      if (overflow > 0) {
        lines.splice(0, overflow);
        dropped += overflow;
      }
    };

    let handle: StreamHandle | null = null;

    handle = streamLogs(
      containerId,
      {
        tail: resuming ? 0 : TAIL,
        search: appliedSearch,
        regex,
        caseSensitive,
        stdout,
        stderr,
      },
      {
        onMessage: (line) => {
          pending.push(line);
          if (!frame) frame = requestAnimationFrame(flush);
        },
        onProblem: (message) => {
          streamProblem = message;
          connecting = false;
        },
        onOpen: () => {
          streamProblem = null;
          connecting = false;
        },
        onError: () => {
          connecting = false;
          streamProblem = 'Log stream disconnected; retrying.';
          // A search that JavaScript accepts can still be rejected by the
          // server's engine. Ask the server whether the search is the cause so
          // the pane reports the real problem instead of retrying forever.
          if (validating || serverFilterError) return;
          validating = true;
          void api
            .validateLogSearch({ search: appliedSearch, regex, caseSensitive })
            .catch((cause: unknown) => {
              if (cancelled) return;
              if (cause instanceof ApiError && cause.status === 400) {
                serverFilterError = cause.message;
                streamProblem = null;
                handle?.close();
              }
            })
            .finally(() => {
              validating = false;
            });
        },
      },
    );

    return () => {
      cancelled = true;
      handle?.close();
      if (frame) cancelAnimationFrame(frame);
    };
  });

  function clearBuffer() {
    if (lines.length === 0 && dropped === 0) return;
    cleared = { lines: [...lines], dropped };
    lines = [];
    dropped = 0;
  }

  function undoClear() {
    if (!cleared) return;
    const restored = cleared;
    cleared = null;
    lines = [...restored.lines, ...lines];
    dropped += restored.dropped;
    const overflow = lines.length - MAX_LINES;
    if (overflow > 0) {
      lines.splice(0, overflow);
      dropped += overflow;
    }
  }

  const downloadHref = $derived(
    logsDownloadUrl(containerId, {
      tail: DOWNLOAD_TAIL,
      search: appliedSearch,
      regex,
      caseSensitive,
      stdout,
      stderr,
    }),
  );

  const downloadLabel = $derived(
    `Download the last ${formatCount(DOWNLOAD_TAIL)} ${
      filter.kind === 'none' ? '' : 'matching '
    }lines as a text file`,
  );

  const emptyText = $derived(
    connecting
      ? 'Connecting to the log stream…'
      : !available
        ? 'No buffered lines remain for this container.'
        : displayError !== null
          ? 'No logs are shown while the search is invalid.'
          : filter.kind !== 'none'
            ? `No buffered line matches “${filter.raw}”.`
            : live
              ? 'Waiting for output…'
              : 'Stream paused.',
  );
</script>

<section
  class="pane"
  class:focused
  aria-label={`Logs for ${container?.name ?? containerId}`}
  onpointerdown={() => app.focusPane(containerId)}
>
  <header class="head">
    <div class="identity">
      <span class="dot" data-state={container?.state ?? 'created'}></span>
      <span class="name">{container?.name ?? containerId}</span>
      <span class="state">{container?.status ?? ''}</span>
    </div>

    {#if running && stat}
      <div class="metrics" aria-label="Live resource usage">
        <span class="metric metric-cpu"><span class="k">cpu</span><span class="v">{formatPercent(stat.cpu_percent)}</span></span>
        <span class="metric metric-mem">
          <span class="k">mem</span>
          <span class="v"
            >{formatBytes(stat.mem_usage)}{stat.mem_limit > 0 ? ` / ${formatBytes(stat.mem_limit)}` : ''}</span
          >
        </span>
        <span class="metric metric-pids"><span class="k">pids</span><span class="v">{formatCount(stat.pids)}</span></span>
      </div>
    {/if}

    <div class="actions">
      <button
        class="icon-btn"
        class:paused={!live}
        aria-label={live ? 'Pause the log stream' : 'Resume the log stream'}
        title={live
          ? 'Pause stream; output written while paused is not collected'
          : 'Resume stream from new output'}
        disabled={!available}
        onclick={() => (live = !live)}
      >
        <Icon name={live ? 'pause' : 'play'} size={15} />
      </button>
      <button
        class="icon-btn"
        aria-label="Clear the buffered lines"
        title="Clear buffer (can be undone)"
        disabled={lines.length === 0 && dropped === 0}
        onclick={clearBuffer}
      >
        <Icon name="trash" size={15} />
      </button>
      {#if available && displayError === null}
        <a
          class="icon-btn"
          href={downloadHref}
          download
          aria-label={downloadLabel}
          title={downloadLabel}
        >
          <Icon name="download" size={15} />
        </a>
      {/if}
      <button
        class="icon-btn"
        aria-label="Close this pane"
        title="Close pane"
        onclick={() => app.closePane(containerId)}
      >
        <Icon name="close" size={15} />
      </button>
    </div>
  </header>

  {#if available}
    <FilterBar
      bind:search
      bind:regex
      bind:caseSensitive
      bind:stdout
      bind:stderr
      error={displayError}
    />
  {/if}

  {#if !available}
    <p class="removed" role="status">
      <Icon name="alert" size={14} />
      <span>This container no longer exists. Buffered lines stay until you close the pane.</span>
      <button class="btn close-removed" onclick={() => app.closePane(containerId)}>
        Close pane
      </button>
    </p>
  {/if}

  <div class="body">
    <LogView {lines} bind:follow {filter} {emptyText} />

    {#if !follow && lines.length > 0}
      <button class="jump" onclick={() => (follow = true)}>
        <Icon name="arrow-down" size={14} /> Latest
      </button>
    {/if}

    {#if streamProblem}
      <p class="problem" role="status">
        <Icon name="alert" size={14} />
        <span>{streamProblem}</span>
      </p>
    {/if}
  </div>

  <footer class="foot">
    <span>{formatCount(lines.length)} {lines.length === 1 ? 'line' : 'lines'}</span>
    {#if dropped > 0}
      <span class="sep">·</span>
      <span title="Older lines discarded to bound memory">{formatCount(dropped)} dropped</span>
    {/if}
    {#if cleared}
      <span class="sep">·</span>
      <span class="undo" role="status">
        Cleared {formatCount(cleared.lines.length)}
        {cleared.lines.length === 1 ? 'line' : 'lines'}
        <button class="undo-btn" onclick={undoClear}>Undo</button>
      </span>
    {/if}
    {#if !live}
      <span class="sep">·</span>
      <span class="paused" title="Output written while paused is not collected"
        >paused · output is not collected</span
      >
    {/if}
  </footer>
</section>

<style>
  .pane {
    display: flex;
    flex-direction: column;
    min-height: 0;
    min-width: 0;
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    background: var(--surface);
    overflow: hidden;
    container-type: inline-size;
    transition: border-color var(--dur) var(--ease);
  }

  .pane.focused {
    border-color: var(--accent-line);
  }

  .head {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 8px 8px 8px 11px;
    border-bottom: 1px solid var(--border);
    background: var(--bg-elev);
    flex: none;
  }

  .identity {
    display: flex;
    align-items: baseline;
    gap: 7px;
    flex: 1 1 auto;
    min-width: 0;
  }

  .name {
    min-width: 0;
    font-size: var(--text-md);
    font-weight: 600;
    color: var(--text-strong);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .state {
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    color: var(--muted-dim);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .metrics {
    display: flex;
    align-items: center;
    gap: 12px;
    flex: none;
  }

  .metric {
    display: flex;
    align-items: baseline;
    gap: 5px;
    white-space: nowrap;
  }

  .metric .k {
    font-size: var(--text-xs);
    font-weight: 600;
    letter-spacing: 0.1em;
    text-transform: uppercase;
    color: var(--muted-dim);
  }

  .metric .v {
    font-family: var(--font-mono);
    font-size: var(--text-sm);
    font-variant-numeric: tabular-nums;
    color: var(--text);
  }

  .actions {
    display: flex;
    align-items: center;
    gap: 1px;
    flex: none;
  }

  /* Only the exceptional state (a paused stream) draws attention, in the same
     warning color as the footer note and the paused dot. */
  .icon-btn.paused {
    background: var(--warn-soft);
    color: var(--warn);
  }

  a.icon-btn {
    text-decoration: none;
  }

  .body {
    position: relative;
    flex: 1;
    min-height: 0;
  }

  .jump {
    position: absolute;
    right: 14px;
    bottom: 14px;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 28px;
    padding: 0 11px;
    border: 1px solid var(--accent);
    border-radius: 999px;
    background: var(--accent);
    color: var(--accent-ink);
    font-size: var(--text-sm);
    font-weight: 600;
    cursor: pointer;
    box-shadow: var(--shadow);
  }

  .problem {
    position: absolute;
    left: 12px;
    bottom: 12px;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    margin: 0;
    padding: 5px 10px;
    border: 1px solid color-mix(in srgb, var(--warn) 45%, var(--border));
    border-radius: var(--radius);
    background: var(--bg-elev);
    color: var(--warn);
    font-size: var(--text-sm);
    box-shadow: var(--shadow);
  }

  .foot {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 4px 11px;
    border-top: 1px solid var(--border);
    background: var(--bg-elev);
    color: var(--muted-dim);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    font-variant-numeric: tabular-nums;
    flex: none;
  }

  .sep {
    opacity: 0.6;
  }

  .paused {
    color: var(--warn);
  }

  .undo {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    color: var(--text);
  }

  .undo-btn {
    padding: 0;
    border: none;
    background: transparent;
    color: var(--accent);
    font: inherit;
    text-decoration: underline;
    cursor: pointer;
  }

  .removed {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 0;
    padding: 7px 11px;
    border-bottom: 1px solid color-mix(in srgb, var(--warn) 45%, var(--border));
    background: color-mix(in srgb, var(--warn) 8%, var(--bg-elev));
    color: var(--warn);
    font-size: var(--text-sm);
    flex: none;
  }

  .removed span {
    flex: 1;
    min-width: 0;
  }

  .close-removed {
    height: 24px;
    flex: none;
  }

  @media (max-width: 640px) {
    .metrics {
      display: none;
    }

    .state {
      display: none;
    }
  }

  /* A pane is often much narrower than the viewport, so adapt the header to
     the pane's own width rather than the window's. */
  @container (max-width: 620px) {
    .state {
      display: none;
    }
  }

  @container (max-width: 560px) {
    .metric-pids {
      display: none;
    }
  }

  @container (max-width: 470px) {
    .metric-mem {
      display: none;
    }
  }

  /* Forced colors flattens every pane border to one color, so the focused
     pane gets a system-colored border and a second line inside it. */
  @media (forced-colors: active) {
    .pane.focused {
      border-color: Highlight;
      outline: 2px solid Highlight;
      outline-offset: -1px;
    }
  }
</style>
