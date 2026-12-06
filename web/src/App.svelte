<script lang="ts">
  import { onMount } from 'svelte';
  import { api, streamContainers, streamStats } from './lib/api';
  import { app } from './lib/store.svelte';
  import EmptyState from './components/EmptyState.svelte';
  import Login from './components/Login.svelte';
  import Mark from './components/Mark.svelte';
  import Notice from './components/Notice.svelte';
  import PaneGrid from './components/PaneGrid.svelte';
  import Sidebar from './components/Sidebar.svelte';
  import TopBar from './components/TopBar.svelte';

  let booting = $state(true);
  let bootError = $state<string | null>(null);

  $effect(() => {
    document.documentElement.dataset.theme = app.theme;
  });

  onMount(() => {
    void bootstrap();
  });

  async function bootstrap() {
    booting = true;
    bootError = null;
    try {
      app.auth = await api.authStatus();
      if (app.auth.authenticated) await load();
    } catch {
      bootError =
        'Could not reach the Dolomi server. Check that it is running, then try again.';
    } finally {
      booting = false;
    }
  }

  async function load() {
    try {
      app.info = await api.info();
    } catch {
      // Version and runtime labels are optional.
    }
    try {
      const data = await api.containers();
      app.replaceContainers(data.containers);
    } catch {
      // The stream below populates the list once it connects.
    }
  }

  async function onAuthenticated() {
    booting = true;
    bootError = null;
    try {
      app.auth = await api.authStatus();
      await load();
    } catch {
      bootError =
        'Signed in, but the application could not load. Check that the server is running, then try again.';
    } finally {
      booting = false;
    }
  }

  async function onSignedOut() {
    app.closeAllPanes();
    app.replaceContainers([]);
    app.replaceStats([]);
    app.containersEverConnected = false;
    try {
      app.auth = await api.authStatus();
    } catch {
      app.auth = null;
      bootError =
        'Signed out, but the server could not be reached. Check that it is running, then try again.';
    }
  }

  // Live container list and stats, active only while authenticated.
  $effect(() => {
    if (!app.auth?.authenticated) return;

    const containers = streamContainers({
      onMessage: (data) => app.replaceContainers(data.containers),
      onOpen: () => {
        app.containersConnected = true;
        app.containersEverConnected = true;
      },
      onError: () => (app.containersConnected = false),
    });

    const stats = streamStats({
      onMessage: (data) => app.replaceStats(data.stats),
      onOpen: () => (app.statsConnected = true),
      onError: () => (app.statsConnected = false),
    });

    return () => {
      containers.close();
      stats.close();
      app.containersConnected = false;
      app.statsConnected = false;
    };
  });
</script>

{#if booting}
  <div class="boot">
    <Mark size={30} />
    <span class="micro">Connecting</span>
  </div>
{:else if bootError || !app.auth}
  <div class="boot">
    <Mark size={30} />
    <h1>Cannot reach the server</h1>
    <p>{bootError ?? 'The server did not report an authentication state.'}</p>
    <button class="btn" onclick={() => void bootstrap()}>Try again</button>
  </div>
{:else if !app.auth.authenticated}
  {#if app.auth.provider === 'simple'}
    <Login onAuthenticated={onAuthenticated} />
  {:else}
    <div class="boot">
      <Mark size={30} />
      <h1>Access denied</h1>
      <p>The forward proxy did not supply an identity header for this request.</p>
      {#if app.auth.logout_url}
        <a class="btn" href={app.auth.logout_url}>Sign in again</a>
      {/if}
    </div>
  {/if}
{:else}
  <div class="shell">
    <TopBar onSignedOut={onSignedOut} />
    <div class="body">
      <Sidebar />
      {#if app.sidebarOpen}
        <button
          class="scrim"
          aria-label="Close the container list"
          onclick={() => (app.sidebarOpen = false)}
        ></button>
      {/if}
      <main class="main">
        {#if app.panes.length === 0}
          <EmptyState />
        {:else}
          <PaneGrid />
        {/if}
      </main>
    </div>
    <Notice />
  </div>
{/if}

<style>
  .shell {
    display: flex;
    flex-direction: column;
    height: 100%;
  }

  .body {
    position: relative;
    display: flex;
    flex: 1;
    min-height: 0;
  }

  .main {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-width: 0;
    min-height: 0;
  }

  /* The container list is a drawer on small viewports; tapping beside it closes
     it, which is what a drawer is expected to do. */
  .scrim {
    display: none;
  }

  @media (max-width: 780px) {
    .scrim {
      display: block;
      position: absolute;
      inset: 0;
      z-index: 20;
      padding: 0;
      border: none;
      background: var(--scrim);
      cursor: default;
    }
  }

  .boot {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 14px;
    height: 100%;
    padding: 24px;
    text-align: center;
  }

  .boot h1 {
    margin: 0;
    font-family: var(--font-mono);
    font-size: var(--text-lg);
    letter-spacing: 0.14em;
    text-transform: uppercase;
    color: var(--text-strong);
  }

  .boot p {
    margin: 0;
    max-width: 46ch;
    color: var(--muted);
    font-size: var(--text-sm);
  }
</style>
