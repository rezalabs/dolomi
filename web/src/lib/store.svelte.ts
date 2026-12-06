import type { AuthStatus, Container, ContainerStat, Info } from './api';

export type Theme = 'dark' | 'light';

/** A message about a pane action, with the state to restore when undone. */
export interface Notice {
  message: string;
  undo: { panes: string[]; focused: string | null } | null;
}

const THEME_KEY = 'dolomi.theme';
const MAX_PANES = 4;

function preferredTheme(): Theme {
  if (typeof localStorage !== 'undefined') {
    const saved = localStorage.getItem(THEME_KEY);
    if (saved === 'light' || saved === 'dark') return saved;
  }
  if (typeof matchMedia !== 'undefined' && matchMedia('(prefers-color-scheme: light)').matches) {
    return 'light';
  }
  return 'dark';
}

class AppStore {
  auth = $state<AuthStatus | null>(null);
  info = $state<Info | null>(null);
  containers = $state<Container[]>([]);
  stats = $state<Record<string, ContainerStat>>({});
  theme = $state<Theme>(preferredTheme());

  containersConnected = $state(false);
  /** Whether the container stream has connected at least once. */
  containersEverConnected = $state(false);
  statsConnected = $state(false);

  /** Container ids opened as log panes, in display order. */
  panes = $state<string[]>([]);
  focusedPane = $state<string | null>(null);
  sidebarOpen = $state(false);
  notice = $state<Notice | null>(null);

  setTheme(theme: Theme): void {
    this.theme = theme;
    try {
      localStorage.setItem(THEME_KEY, theme);
    } catch {
      /* storage may be unavailable; the in-memory theme still applies */
    }
  }

  toggleTheme(): void {
    this.setTheme(this.theme === 'dark' ? 'light' : 'dark');
  }

  container(id: string | null): Container | undefined {
    if (!id) return undefined;
    return this.containers.find((container) => container.id === id);
  }

  openPane(id: string): void {
    this.notice = null;
    if (this.panes.includes(id)) {
      this.focusedPane = id;
      this.sidebarOpen = false;
      return;
    }
    if (this.panes.length >= MAX_PANES) {
      // The displaced pane is named and can be restored, because silently
      // closing another view takes away work the user did not ask to lose.
      const displaced = this.panes[0];
      const snapshot = { panes: [...this.panes], focused: this.focusedPane };
      this.panes = [...this.panes.slice(1), id];
      this.notice = {
        message: `Four panes is the limit. Closed ${this.label(displaced)} to open ${this.label(id)}.`,
        undo: snapshot,
      };
    } else {
      this.panes = [...this.panes, id];
    }
    this.focusedPane = id;
    this.sidebarOpen = false;
  }

  closePane(id: string): void {
    this.notice = null;
    const index = this.panes.indexOf(id);
    if (index === -1) return;
    const snapshot = { panes: [...this.panes], focused: this.focusedPane };
    this.panes = this.panes.filter((pane) => pane !== id);
    if (this.focusedPane === id) {
      this.focusedPane = this.panes.at(-1) ?? null;
    }
    // A pane for a container that is already gone has nothing to reopen.
    if (this.container(id)) {
      this.notice = { message: `Closed ${this.label(id)}.`, undo: snapshot };
    }
  }

  dismissNotice(): void {
    this.notice = null;
  }

  undoNotice(): void {
    const undo = this.notice?.undo;
    if (!undo) return;
    this.panes = [...undo.panes];
    this.focusedPane = undo.focused;
    this.notice = null;
  }

  private label(id: string): string {
    return this.container(id)?.name ?? id;
  }

  focusPane(id: string): void {
    this.focusedPane = id;
  }

  closeAllPanes(): void {
    this.panes = [];
    this.focusedPane = null;
    this.notice = null;
  }

  replaceContainers(containers: Container[]): void {
    // Panes outlive the container catalog: a removed container leaves its pane
    // in place with an explicit notice, so buffered output never vanishes
    // without an explanation.
    this.containers = containers;
  }

  replaceStats(stats: ContainerStat[]): void {
    const next: Record<string, ContainerStat> = {};
    for (const stat of stats) next[stat.id] = stat;
    this.stats = next;
  }
}

export const app = new AppStore();
