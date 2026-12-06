import { describe, expect, it, vi } from 'vitest';

import { formatBytes, formatCount, formatPercent, formatTimestamp } from './format';

describe('formatBytes', () => {
  it('formats zero, negative, and non-finite values as zero bytes', () => {
    expect(formatBytes(0)).toBe('0 B');
    expect(formatBytes(-1)).toBe('0 B');
    expect(formatBytes(Number.NaN)).toBe('0 B');
    expect(formatBytes(Number.POSITIVE_INFINITY)).toBe('0 B');
  });

  it('formats whole bytes below the first unit boundary without decimals', () => {
    expect(formatBytes(1)).toBe('1 B');
    expect(formatBytes(1023)).toBe('1023 B');
  });

  it('switches units at the 1024 boundary', () => {
    expect(formatBytes(1024)).toBe('1.0 KB');
    expect(formatBytes(1536)).toBe('1.5 KB');
    expect(formatBytes(1024 ** 2)).toBe('1.0 MB');
    expect(formatBytes(1024 ** 3)).toBe('1.0 GB');
    expect(formatBytes(1024 ** 4)).toBe('1.0 TB');
  });

  it('drops decimals once the value reaches three significant digits', () => {
    expect(formatBytes(100 * 1024)).toBe('100 KB');
  });

  it('caps the unit at petabytes', () => {
    expect(formatBytes(1024 ** 6)).toBe('1024 PB');
  });
});

describe('formatPercent', () => {
  it('formats zero, negative, and non-finite values as zero percent', () => {
    expect(formatPercent(0)).toBe('0%');
    expect(formatPercent(-5)).toBe('0%');
    expect(formatPercent(Number.NaN)).toBe('0%');
    expect(formatPercent(Number.POSITIVE_INFINITY)).toBe('0%');
  });

  it('uses one decimal below one hundred', () => {
    expect(formatPercent(12.5)).toBe('12.5%');
    expect(formatPercent(99.9)).toBe('99.9%');
  });

  it('drops decimals at one hundred and above', () => {
    expect(formatPercent(100)).toBe('100%');
    expect(formatPercent(150.7)).toBe('151%');
  });
});

describe('formatTimestamp', () => {
  it('returns an empty string for a missing timestamp', () => {
    expect(formatTimestamp(null)).toBe('');
  });

  it('returns the original text when the timestamp cannot be parsed', () => {
    expect(formatTimestamp('not-a-date')).toBe('not-a-date');
  });

  it('formats local wall-clock time with milliseconds', () => {
    const local = new Date(2024, 4, 1, 9, 8, 7, 6);
    expect(formatTimestamp(local.toISOString())).toBe('09:08:07.006');
  });
});

describe('formatCount', () => {
  it('returns a plain string for numbers that need no grouping', () => {
    expect(formatCount(0)).toBe('0');
    expect(formatCount(999)).toBe('999');
  });

  it('preserves every digit of a large number', () => {
    expect(formatCount(1234567).replace(/\D/g, '')).toBe('1234567');
    expect(formatCount(1234567).length).toBeGreaterThanOrEqual('1234567'.length);
  });

  it('uses the runtime locale-aware number formatting', () => {
    const spy = vi.spyOn(Number.prototype, 'toLocaleString').mockReturnValue('1,234');
    expect(formatCount(1234)).toBe('1,234');
    expect(spy).toHaveBeenCalledWith();
  });
});
