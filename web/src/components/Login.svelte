<script lang="ts">
  import { ApiError, api } from '../lib/api';
  import Mark from './Mark.svelte';

  let { onAuthenticated }: { onAuthenticated: () => void } = $props();

  let password = $state('');
  let error = $state<string | null>(null);
  let busy = $state(false);

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    if (busy || password === '') return;
    busy = true;
    error = null;
    try {
      await api.login(password);
      password = '';
      onAuthenticated();
    } catch (cause) {
      if (cause instanceof ApiError && cause.status === 401) {
        error = 'Incorrect password.';
      } else if (cause instanceof ApiError && cause.status === 429) {
        error = 'Too many attempts. Wait a moment, then try again.';
      } else if (cause instanceof ApiError && cause.status === 403) {
        error = 'The sign-in request was rejected. Reload the page, then try again.';
      } else {
        error = 'Could not sign in. Check that the server is running, then try again.';
      }
    } finally {
      busy = false;
    }
  }
</script>

<main class="login">
  <form class="card" onsubmit={submit}>
    <Mark size={32} />
    <h1>Dolomi</h1>
    <p class="lede">Enter the password to read container logs.</p>

    <label class="label" for="password">Password</label>
    <input
      id="password"
      class="field"
      type="password"
      autocomplete="current-password"
      aria-invalid={error !== null ? 'true' : 'false'}
      aria-describedby={error !== null ? 'login-error' : undefined}
      bind:value={password}
    />

    {#if error}
      <p class="error" id="login-error" role="alert">{error}</p>
    {/if}

    <button class="btn btn-primary submit" type="submit" disabled={busy || password === ''}>
      {busy ? 'Signing in…' : 'Sign in'}
    </button>
  </form>
</main>

<style>
  .login {
    display: flex;
    align-items: center;
    justify-content: center;
    min-height: 100%;
    padding: 24px;
  }

  .card {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    width: min(360px, 100%);
    padding: 26px;
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    background: var(--surface);
  }

  h1 {
    margin: 14px 0 0;
    font-family: var(--font-mono);
    font-size: var(--text-lg);
    font-weight: 700;
    letter-spacing: 0.16em;
    text-transform: uppercase;
    color: var(--text-strong);
  }

  .lede {
    margin: 6px 0 20px;
    color: var(--muted);
    font-size: var(--text-sm);
  }

  .label {
    margin-bottom: 6px;
    font-size: var(--text-xs);
    font-weight: 600;
    letter-spacing: 0.1em;
    text-transform: uppercase;
    color: var(--muted);
  }

  .field {
    height: 34px;
  }

  .error {
    margin: 10px 0 0;
    color: var(--error);
    font-size: var(--text-sm);
  }

  .submit {
    width: 100%;
    height: 34px;
    margin-top: 18px;
  }
</style>
