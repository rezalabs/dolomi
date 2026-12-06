<script lang="ts">
  import { api } from '../lib/api';
  import { app } from '../lib/store.svelte';
  import Icon from './Icon.svelte';
  import Mark from './Mark.svelte';

  let { onSignedOut }: { onSignedOut: () => void } = $props();

  let signingOut = $state(false);

  async function signOut() {
    signingOut = true;
    try {
      await api.logout();
    } catch {
      app.notice = {
        message: 'Could not sign out. Check the connection, then try again.',
        undo: null,
      };
      return;
    } finally {
      signingOut = false;
    }
    onSignedOut();
  }

  function onKeydown(event: KeyboardEvent) {
    if (event.key === 'Escape' && app.sidebarOpen) app.sidebarOpen = false;
  }
</script>

<svelte:window onkeydown={onKeydown} />

<header class="topbar">
  <button
    class="icon-btn menu"
    aria-label="Toggle the container list"
    aria-controls="container-sidebar"
    aria-expanded={app.sidebarOpen}
    onclick={() => (app.sidebarOpen = !app.sidebarOpen)}
  >
    <Icon name="menu" />
  </button>

  <div class="brand">
    <Mark size={20} />
    <span class="wordmark">Dolomi</span>
  </div>

  {#if app.info}
    <span class="pill" title={`Dolomi ${app.info.version}`}>{app.info.runtime}</span>
  {/if}

  {#if !app.containersConnected}
    <span
      class="reconnect"
      role="status"
      title={app.containersEverConnected
        ? 'The connection to the server dropped'
        : 'Connecting to the server'}
    >
      <span class="dot" data-state="restarting"></span>
      {app.containersEverConnected ? 'Reconnecting' : 'Connecting'}
    </span>
  {/if}

  <div class="spacer"></div>

  {#if app.auth?.provider === 'simple'}
    <button class="icon-btn" aria-label="Sign out" title="Sign out" disabled={signingOut} onclick={signOut}>
      <Icon name="logout" />
    </button>
  {:else if app.auth?.provider === 'proxy' && app.auth.logout_url}
    <a class="btn" href={app.auth.logout_url}>Sign out</a>
  {/if}

  <button
    class="icon-btn"
    aria-label={app.theme === 'dark' ? 'Switch to light theme' : 'Switch to dark theme'}
    title={app.theme === 'dark' ? 'Switch to light theme' : 'Switch to dark theme'}
    onclick={() => app.toggleTheme()}
  >
    <Icon name={app.theme === 'dark' ? 'sun' : 'moon'} />
  </button>
</header>

<style>
  .topbar {
    display: flex;
    align-items: center;
    gap: 10px;
    height: var(--topbar-h);
    padding: 0 12px;
    border-bottom: 1px solid var(--border);
    background: var(--bg-elev);
    flex: none;
  }

  .menu {
    display: none;
  }

  .brand {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .wordmark {
    font-family: var(--font-mono);
    font-size: var(--text-sm);
    font-weight: 700;
    letter-spacing: 0.18em;
    text-transform: uppercase;
    color: var(--text-strong);
  }

  .reconnect {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: var(--text-xs);
    font-weight: 600;
    letter-spacing: 0.08em;
    text-transform: uppercase;
    color: var(--warn);
  }

  .spacer {
    flex: 1;
  }

  @media (max-width: 780px) {
    .menu {
      display: inline-flex;
    }
  }
</style>
