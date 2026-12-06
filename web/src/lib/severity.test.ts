import { describe, expect, it } from 'vitest';

import { severityOf } from './severity';

describe('severityOf', () => {
  it('detects error markers', () => {
    expect(severityOf('request failed')).toBe('error');
    expect(severityOf('FATAL: out of memory')).toBe('error');
    expect(severityOf('panic: index out of range')).toBe('error');
    expect(severityOf('unhandled exception')).toBe('error');
  });

  it('detects warning markers', () => {
    expect(severityOf('warning: deprecated call')).toBe('warn');
    expect(severityOf('warn: retrying')).toBe('warn');
  });

  it('detects debug and trace markers', () => {
    expect(severityOf('debug: cache hit')).toBe('debug');
    expect(severityOf('trace span started')).toBe('debug');
  });

  it('ranks errors above warnings and warnings above debug', () => {
    expect(severityOf('warn: error ahead')).toBe('error');
    expect(severityOf('debug: warning ahead')).toBe('warn');
  });

  it('reads structured severity fields', () => {
    expect(severityOf('{"level":"error","msg":"boom"}')).toBe('error');
    expect(severityOf('{"severity":"warning"}')).toBe('warn');
    expect(severityOf('{"level":"trace"}')).toBe('debug');
    expect(severityOf('level=critical boot failed')).toBe('error');
    expect(severityOf('level=warn disk almost full')).toBe('warn');
  });

  it('stays neutral without a marker', () => {
    expect(severityOf('listening on port 8080')).toBe('none');
    expect(severityOf('')).toBe('none');
  });

  it('does not match a marker inside a larger word', () => {
    expect(severityOf('the erroring thing')).toBe('none');
    expect(severityOf('debugger attached')).toBe('none');
  });
});
