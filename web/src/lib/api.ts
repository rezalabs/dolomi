/** A container as reported by the server. */
export interface Container {
  id: string;
  short_id: string;
  name: string;
  image: string;
  state: string;
  status: string;
  created: number;
  labels: Record<string, string>;
}

/** Which stream a log line was written to. */
export type LogStreamName = 'stdout' | 'stderr' | 'console';

export interface LogLine {
  ts: string | null;
  stream: LogStreamName;
  msg: string;
}

export interface ContainerStat {
  id: string;
  cpu_percent: number;
  mem_usage: number;
  mem_limit: number;
  mem_percent: number;
  pids: number;
}

export interface AuthStatus {
  provider: 'none' | 'simple' | 'proxy';
  authenticated: boolean;
  user: string | null;
  logout_url: string | null;
  login_required: boolean;
}

export interface Info {
  version: string;
  runtime: string;
}

export class ApiError extends Error {
  status: number;

  constructor(message: string, status: number) {
    super(message);
    this.name = 'ApiError';
    this.status = status;
  }
}

async function readJson<T>(response: Response): Promise<T> {
  if (!response.ok) {
    let message = `Request failed with status ${response.status}`;
    const body: unknown = await response.json().catch(() => undefined);
    if (body && typeof body === 'object' && 'error' in body) {
      const candidate = (body as { error?: unknown }).error;
      if (typeof candidate === 'string' && candidate.length > 0) {
        message = candidate;
      }
    }
    throw new ApiError(message, response.status);
  }
  return (await response.json()) as T;
}

/**
 * Read the double-submit CSRF token that `/api/auth/status` writes into a
 * readable cookie. The session cookie stays HttpOnly; only this token is
 * exposed to script, and it is useless without a same-origin request.
 */
function csrfToken(): string {
  // The server writes a base64url token, so the raw cookie value is used as-is.
  const match = document.cookie.match(/(?:^|;\s*)dolomi_csrf=([^;]*)/);
  return match ? match[1] : '';
}

export const api = {
  authStatus: (): Promise<AuthStatus> => fetch('/api/auth/status').then(readJson<AuthStatus>),
  login: (password: string): Promise<{ ok: boolean }> =>
    fetch('/api/auth/login', {
      method: 'POST',
      headers: { 'content-type': 'application/json', 'x-csrf-token': csrfToken() },
      body: JSON.stringify({ password }),
    }).then(readJson<{ ok: boolean }>),
  logout: (): Promise<{ ok: boolean }> =>
    fetch('/api/auth/logout', {
      method: 'POST',
      headers: { 'x-csrf-token': csrfToken() },
    }).then(readJson<{ ok: boolean }>),
  info: (): Promise<Info> => fetch('/api/info').then(readJson<Info>),
  containers: (): Promise<{ containers: Container[] }> =>
    fetch('/api/containers').then(readJson<{ containers: Container[] }>),
  /** Check a search against the server's regular-expression engine. */
  validateLogSearch: (query: LogQuery): Promise<{ ok: boolean }> =>
    fetch(`/api/logs/validate?${logParams(query, false)}`).then(readJson<{ ok: boolean }>),
};

export interface LogQuery {
  tail?: number;
  since?: number;
  search?: string;
  regex?: boolean;
  caseSensitive?: boolean;
  stdout?: boolean;
  stderr?: boolean;
}

function logParams(query: LogQuery, includeSince: boolean): URLSearchParams {
  const params = new URLSearchParams();
  if (query.tail != null) params.set('tail', String(query.tail));
  if (includeSince && query.since != null && query.since > 0) {
    params.set('since', String(query.since));
  }
  if (query.search) params.set('search', query.search);
  if (query.regex) params.set('regex', 'true');
  if (query.caseSensitive) params.set('case', 'true');
  if (query.stdout === false) params.set('stdout', 'false');
  if (query.stderr === false) params.set('stderr', 'false');
  return params;
}

export function logsStreamUrl(id: string, query: LogQuery): string {
  return `/api/containers/${encodeURIComponent(id)}/logs/stream?${logParams(query, true)}`;
}

export function logsDownloadUrl(id: string, query: LogQuery): string {
  return `/api/containers/${encodeURIComponent(id)}/logs/download?${logParams(query, false)}`;
}

export interface StreamHandle {
  close(): void;
}

export interface StreamHandlers<T> {
  onMessage(data: T): void;
  /** A problem reported by the server inside the stream, not a transport error. */
  onProblem?(message: string): void;
  onOpen?(): void;
  /** A transport error. EventSource retries transient failures on its own. */
  onError?(): void;
}

function openStream<T>(url: string, eventName: string, handlers: StreamHandlers<T>): StreamHandle {
  const source = new EventSource(url);
  let closed = false;

  source.addEventListener('open', () => {
    if (!closed) handlers.onOpen?.();
  });

  source.addEventListener(eventName, (event) => {
    if (closed || !(event instanceof MessageEvent)) return;
    const raw: unknown = event.data;
    if (typeof raw !== 'string') return;
    try {
      // The server owns this payload shape; parse defensively and ignore
      // malformed frames rather than tearing down the stream.
      handlers.onMessage(JSON.parse(raw) as T);
    } catch {
      /* ignore a malformed frame */
    }
  });

  source.addEventListener('problem', (event) => {
    if (closed || !(event instanceof MessageEvent)) return;
    const raw: unknown = event.data;
    if (typeof raw === 'string') handlers.onProblem?.(raw);
  });

  source.addEventListener('error', () => {
    if (!closed) handlers.onError?.();
  });

  return {
    close() {
      closed = true;
      source.close();
    },
  };
}

export function streamContainers(
  handlers: StreamHandlers<{ containers: Container[] }>,
): StreamHandle {
  return openStream('/api/containers/stream', 'containers', handlers);
}

export function streamStats(handlers: StreamHandlers<{ stats: ContainerStat[] }>): StreamHandle {
  return openStream('/api/stats/stream', 'stats', handlers);
}

export function streamLogs(
  id: string,
  query: LogQuery,
  handlers: StreamHandlers<LogLine>,
): StreamHandle {
  return openStream(logsStreamUrl(id, query), 'log', handlers);
}
