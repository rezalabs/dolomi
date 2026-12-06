import { beforeEach, describe, expect, it, vi } from 'vitest';

import {
  ApiError,
  api,
  logsDownloadUrl,
  logsStreamUrl,
  streamContainers,
  streamLogs,
  streamStats,
} from './api';

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'content-type': 'application/json' },
  });
}

function paramsOf(url: string): URLSearchParams {
  return new URLSearchParams(url.slice(url.indexOf('?') + 1));
}

describe('log url builders', () => {
  it('encodes the container id in stream and download URLs', () => {
    expect(logsStreamUrl('a/b c', {})).toBe('/api/containers/a%2Fb%20c/logs/stream?');
    expect(logsDownloadUrl('a/b c', {})).toBe('/api/containers/a%2Fb%20c/logs/download?');
  });

  it('serialises every stream parameter', () => {
    const params = paramsOf(
      logsStreamUrl('abc', {
        tail: 200,
        search: 'user=42',
        regex: true,
        caseSensitive: true,
        stdout: false,
        stderr: false,
      }),
    );
    expect(params.get('tail')).toBe('200');
    expect(params.get('search')).toBe('user=42');
    expect(params.get('regex')).toBe('true');
    expect(params.get('case')).toBe('true');
    expect(params.get('stdout')).toBe('false');
    expect(params.get('stderr')).toBe('false');
  });

  it('includes a positive since only on the stream endpoint', () => {
    expect(logsStreamUrl('abc', { since: 100 })).toContain('since=100');
    expect(logsDownloadUrl('abc', { since: 100 })).not.toContain('since');
  });

  it('omits a zero or absent since', () => {
    expect(logsStreamUrl('abc', { since: 0 })).not.toContain('since');
    expect(logsStreamUrl('abc', {})).not.toContain('since');
  });

  it('omits parameters left at their defaults', () => {
    const params = paramsOf(logsStreamUrl('abc', { regex: false }));
    expect(params.has('regex')).toBe(false);
    expect(params.has('case')).toBe(false);
    expect(params.has('stdout')).toBe(false);
    expect(params.has('stderr')).toBe(false);
    expect(params.has('search')).toBe(false);
  });
});

describe('response handling', () => {
  beforeEach(() => {
    vi.stubGlobal('fetch', vi.fn());
    document.cookie = 'dolomi_csrf=; Max-Age=0; path=/';
  });

  it('returns the parsed body on success', async () => {
    vi.mocked(fetch).mockResolvedValue(jsonResponse({ containers: [] }));
    await expect(api.containers()).resolves.toEqual({ containers: [] });
  });

  it('surfaces the server error message and the status code', async () => {
    vi.mocked(fetch).mockResolvedValue(jsonResponse({ error: 'container not found' }, 404));
    await expect(api.containers()).rejects.toMatchObject({
      name: 'ApiError',
      message: 'container not found',
      status: 404,
    });
  });

  it('falls back to a generic message when the error body is not JSON', async () => {
    vi.mocked(fetch).mockResolvedValue(new Response('boom', { status: 502 }));
    await expect(api.containers()).rejects.toMatchObject({
      name: 'ApiError',
      message: 'Request failed with status 502',
      status: 502,
    });
  });

  it('ignores an error field that is not a non-empty string', async () => {
    vi.mocked(fetch).mockResolvedValue(jsonResponse({ error: 42 }, 500));
    await expect(api.containers()).rejects.toMatchObject({
      message: 'Request failed with status 500',
      status: 500,
    });
  });

  it('rejects with an ApiError instance', async () => {
    vi.mocked(fetch).mockResolvedValue(jsonResponse({ error: 'nope' }, 403));
    await expect(api.logout()).rejects.toBeInstanceOf(ApiError);
  });

  it('posts the password as JSON with the CSRF token', async () => {
    document.cookie = 'dolomi_csrf=csrf-value; path=/';
    const fetchMock = vi.mocked(fetch);
    fetchMock.mockResolvedValue(jsonResponse({ ok: true }));
    await expect(api.login('hunter2')).resolves.toEqual({ ok: true });
    expect(fetchMock).toHaveBeenCalledWith('/api/auth/login', {
      method: 'POST',
      headers: { 'content-type': 'application/json', 'x-csrf-token': 'csrf-value' },
      body: JSON.stringify({ password: 'hunter2' }),
    });
  });

  it('sends the CSRF token on logout', async () => {
    document.cookie = 'dolomi_csrf=csrf-value; path=/';
    const fetchMock = vi.mocked(fetch);
    fetchMock.mockResolvedValue(jsonResponse({ ok: true }));
    await expect(api.logout()).resolves.toEqual({ ok: true });
    expect(fetchMock).toHaveBeenCalledWith('/api/auth/logout', {
      method: 'POST',
      headers: { 'x-csrf-token': 'csrf-value' },
    });
  });

  it('sends an empty CSRF token when the cookie is absent', async () => {
    const fetchMock = vi.mocked(fetch);
    fetchMock.mockResolvedValue(jsonResponse({ ok: true }));
    await api.logout();
    expect(fetchMock).toHaveBeenCalledWith('/api/auth/logout', {
      method: 'POST',
      headers: { 'x-csrf-token': '' },
    });
  });

  it('validates a log search against the server engine', async () => {
    const fetchMock = vi.mocked(fetch);
    fetchMock.mockResolvedValue(jsonResponse({ ok: true }));
    await expect(api.validateLogSearch({ search: '(?<=a)b', regex: true })).resolves.toEqual({
      ok: true,
    });
    expect(fetchMock).toHaveBeenCalledWith('/api/logs/validate?search=%28%3F%3C%3Da%29b&regex=true');
  });

  it('surfaces the reason a log search was rejected', async () => {
    vi.mocked(fetch).mockResolvedValue(
      jsonResponse({ error: 'invalid search: look-around is not supported' }, 400),
    );
    await expect(api.validateLogSearch({ search: '(?<=a)b', regex: true })).rejects.toMatchObject({
      name: 'ApiError',
      status: 400,
      message: 'invalid search: look-around is not supported',
    });
  });
});

/** Minimal EventSource stand-in that records handlers and lets a test emit. */
class FakeEventSource {
  static instances: FakeEventSource[] = [];

  readonly url: string;
  closed = false;
  private readonly listeners = new Map<string, Array<(event: Event) => void>>();

  constructor(url: string) {
    this.url = url;
    FakeEventSource.instances.push(this);
  }

  addEventListener(type: string, listener: (event: Event) => void): void {
    const list = this.listeners.get(type) ?? [];
    list.push(listener);
    this.listeners.set(type, list);
  }

  close(): void {
    this.closed = true;
  }

  emit(type: string, data?: string): void {
    const event: Event = data === undefined ? new Event(type) : new MessageEvent(type, { data });
    for (const listener of this.listeners.get(type) ?? []) listener(event);
  }
}

function latestSource(): FakeEventSource {
  const source = FakeEventSource.instances.at(-1);
  if (!source) throw new Error('no EventSource was created');
  return source;
}

describe('event streams', () => {
  beforeEach(() => {
    FakeEventSource.instances = [];
    // The fake substitutes for the DOM constructor; the cast stands in for the
    // runtime EventSource the browser provides.
    vi.stubGlobal('EventSource', FakeEventSource as unknown as typeof EventSource);
  });

  it('reports the open event', () => {
    const onOpen = vi.fn();
    streamContainers({ onMessage: vi.fn(), onOpen });
    latestSource().emit('open');
    expect(onOpen).toHaveBeenCalledTimes(1);
  });

  it('parses the named event payload as JSON', () => {
    const onMessage = vi.fn();
    streamStats({ onMessage });
    latestSource().emit('stats', JSON.stringify({ stats: [] }));
    expect(onMessage).toHaveBeenCalledWith({ stats: [] });
  });

  it('ignores a malformed frame without throwing', () => {
    const onMessage = vi.fn();
    streamContainers({ onMessage });
    expect(() => latestSource().emit('containers', '{not json')).not.toThrow();
    expect(onMessage).not.toHaveBeenCalled();
  });

  it('forwards a server problem message', () => {
    const onProblem = vi.fn();
    streamContainers({ onMessage: vi.fn(), onProblem });
    latestSource().emit('problem', 'container not found');
    expect(onProblem).toHaveBeenCalledWith('container not found');
  });

  it('reports a transport error', () => {
    const onError = vi.fn();
    streamContainers({ onMessage: vi.fn(), onError });
    latestSource().emit('error');
    expect(onError).toHaveBeenCalledTimes(1);
  });

  it('stops delivering events after close', () => {
    const onMessage = vi.fn();
    const handle = streamContainers({ onMessage });
    const source = latestSource();
    handle.close();
    expect(source.closed).toBe(true);
    source.emit('containers', JSON.stringify({ containers: [] }));
    expect(onMessage).not.toHaveBeenCalled();
  });

  it('opens the log endpoint with the serialised query', () => {
    streamLogs('abc', { tail: 50, search: 'error' }, { onMessage: vi.fn() });
    const source = latestSource();
    expect(source.url).toContain('/api/containers/abc/logs/stream?');
    expect(source.url).toContain('tail=50');
    expect(source.url).toContain('search=error');
  });
});
