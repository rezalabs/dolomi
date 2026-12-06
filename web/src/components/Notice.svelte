<script lang="ts">
  import { app } from '../lib/store.svelte';
  import Icon from './Icon.svelte';

  /** Long enough to read the message and undo a mistaken action. */
  const DISMISS_MS = 30_000;

  $effect(() => {
    if (!app.notice) return;
    const timer = setTimeout(() => app.dismissNotice(), DISMISS_MS);
    return () => clearTimeout(timer);
  });
</script>

{#if app.notice}
  <div class="notice" role="status">
    <span class="text">{app.notice.message}</span>
    {#if app.notice.undo}
      <button class="btn undo" onclick={() => app.undoNotice()}>Undo</button>
    {/if}
    <button
      class="icon-btn"
      aria-label="Dismiss this message"
      title="Dismiss"
      onclick={() => app.dismissNotice()}
    >
      <Icon name="close" size={13} />
    </button>
  </div>
{/if}

<style>
  .notice {
    position: fixed;
    left: 50%;
    bottom: 18px;
    z-index: 40;
    display: flex;
    align-items: center;
    gap: 10px;
    max-width: min(560px, calc(100vw - 24px));
    padding: 7px 7px 7px 14px;
    border: 1px solid var(--border-control);
    border-radius: var(--radius);
    background: var(--bg-elev);
    box-shadow: var(--shadow);
    transform: translateX(-50%);
  }

  .text {
    min-width: 0;
    color: var(--text);
    font-size: var(--text-sm);
  }

  .undo {
    height: 24px;
    padding: 0 9px;
    flex: none;
    font-size: var(--text-sm);
  }
</style>
