import { beforeEach, describe, expect, it, vi } from 'vitest';

import type { Container, ContainerStat } from './api';
import { app } from './store.svelte';

function container(id: string): Container {
  return {
    id,
    short_id: id,
    name: id,
    image: 'img',
    state: 'running',
    status: 'Up',
    created: 0,
    labels: {},
  };
}

function stat(id: string): ContainerStat {
  return { id, cpu_percent: 1, mem_usage: 2, mem_limit: 3, mem_percent: 4, pids: 5 };
}

beforeEach(() => {
  app.containers = [];
  app.stats = {};
  app.panes = [];
  app.focusedPane = null;
  app.sidebarOpen = false;
  app.notice = null;
  app.containersConnected = false;
  app.containersEverConnected = false;
  app.theme = 'dark';
  localStorage.clear();
});

describe('container lookup', () => {
  it('finds a container by id and ignores missing ids', () => {
    app.containers = [container('a'), container('b')];
    expect(app.container('a')?.id).toBe('a');
    expect(app.container('missing')).toBeUndefined();
    expect(app.container(null)).toBeUndefined();
  });
});

describe('pane management', () => {
  it('opens a pane, focuses it, and closes the sidebar', () => {
    app.sidebarOpen = true;
    app.openPane('a');
    expect(app.panes).toEqual(['a']);
    expect(app.focusedPane).toBe('a');
    expect(app.sidebarOpen).toBe(false);
  });

  it('focuses an already open pane without duplicating it', () => {
    app.openPane('a');
    app.openPane('b');
    app.openPane('a');
    expect(app.panes).toEqual(['a', 'b']);
    expect(app.focusedPane).toBe('a');
  });

  it('evicts the oldest pane beyond the four-pane limit', () => {
    app.containers = ['a', 'b', 'c', 'd', 'e'].map(container);
    for (const id of ['a', 'b', 'c', 'd', 'e']) app.openPane(id);
    expect(app.panes).toEqual(['b', 'c', 'd', 'e']);
    expect(app.focusedPane).toBe('e');
    expect(app.notice?.message).toBe('Four panes is the limit. Closed a to open e.');
  });

  it('restores the displaced pane when the eviction is undone', () => {
    app.containers = ['a', 'b', 'c', 'd', 'e'].map(container);
    for (const id of ['a', 'b', 'c', 'd']) app.openPane(id);
    app.openPane('e');
    app.undoNotice();
    expect(app.panes).toEqual(['a', 'b', 'c', 'd']);
    expect(app.focusedPane).toBe('d');
    expect(app.notice).toBeNull();
  });

  it('clears a pending undo when a later pane action replaces it', () => {
    app.containers = ['a', 'b', 'c', 'd', 'e'].map(container);
    for (const id of ['a', 'b', 'c', 'd']) app.openPane(id);
    app.openPane('e');
    app.closePane('e');
    expect(app.notice?.message).toBe('Closed e.');
    expect(app.notice?.undo?.panes).toEqual(['b', 'c', 'd', 'e']);
  });

  it('closes a pane and focuses the most recent survivor', () => {
    app.openPane('a');
    app.openPane('b');
    app.closePane('b');
    expect(app.panes).toEqual(['a']);
    expect(app.focusedPane).toBe('a');
  });

  it('leaves focus untouched when another pane closes', () => {
    app.containers = [container('a'), container('b')];
    app.openPane('a');
    app.openPane('b');
    app.closePane('a');
    expect(app.panes).toEqual(['b']);
    expect(app.focusedPane).toBe('b');
  });

  it('offers an undo after closing a pane', () => {
    app.containers = [container('a')];
    app.openPane('a');
    app.closePane('a');
    expect(app.panes).toEqual([]);
    expect(app.notice?.message).toBe('Closed a.');
    app.undoNotice();
    expect(app.panes).toEqual(['a']);
    expect(app.focusedPane).toBe('a');
  });

  it('clears focus when the last pane closes', () => {
    app.openPane('a');
    app.closePane('a');
    expect(app.panes).toEqual([]);
    expect(app.focusedPane).toBeNull();
  });

  it('closes every pane', () => {
    app.openPane('a');
    app.openPane('b');
    app.closeAllPanes();
    expect(app.panes).toEqual([]);
    expect(app.focusedPane).toBeNull();
  });

  it('focuses a pane on demand', () => {
    app.openPane('a');
    app.openPane('b');
    app.focusPane('a');
    expect(app.focusedPane).toBe('a');
  });
});

describe('container replacement', () => {
  it('keeps panes for containers that disappeared', () => {
    app.containers = [container('a'), container('b')];
    app.openPane('a');
    app.openPane('b');
    app.replaceContainers([container('a')]);
    expect(app.panes).toEqual(['a', 'b']);
    expect(app.focusedPane).toBe('b');
  });

  it('keeps the surviving panes when every container remains', () => {
    app.openPane('a');
    app.openPane('b');
    app.replaceContainers([container('a'), container('b')]);
    expect(app.panes).toEqual(['a', 'b']);
    expect(app.focusedPane).toBe('b');
  });
});

describe('stats replacement', () => {
  it('indexes stats by container id', () => {
    app.replaceStats([stat('a'), stat('b')]);
    expect(Object.keys(app.stats)).toEqual(['a', 'b']);
    expect(app.stats['a']?.pids).toBe(5);
  });

  it('drops stats that are no longer reported', () => {
    app.replaceStats([stat('a')]);
    app.replaceStats([stat('b')]);
    expect(app.stats['a']).toBeUndefined();
    expect(app.stats['b']?.id).toBe('b');
  });
});

describe('theme', () => {
  it('stores the selected theme', () => {
    app.setTheme('light');
    expect(app.theme).toBe('light');
    expect(localStorage.getItem('dolomi.theme')).toBe('light');
  });

  it('toggles between dark and light', () => {
    app.setTheme('dark');
    app.toggleTheme();
    expect(app.theme).toBe('light');
    app.toggleTheme();
    expect(app.theme).toBe('dark');
  });

  it('prefers a saved theme on load', async () => {
    localStorage.setItem('dolomi.theme', 'light');
    vi.resetModules();
    const { app: fresh } = await import('./store.svelte');
    expect(fresh.theme).toBe('light');
  });
});
