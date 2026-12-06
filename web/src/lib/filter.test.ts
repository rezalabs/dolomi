import { describe, expect, it } from 'vitest';

import { NO_FILTER, compileFilter, highlight, isValidRegex } from './filter';
import type { Segment } from './filter';

/** Render hit segments in brackets so the marked spans are explicit. */
function rendered(segments: Segment[]): string {
  return segments.map((segment) => (segment.hit ? `[${segment.text}]` : segment.text)).join('');
}

describe('isValidRegex', () => {
  it('accepts an empty pattern', () => {
    expect(isValidRegex('')).toBe(true);
  });

  it('accepts a valid pattern', () => {
    expect(isValidRegex('user=\\d+')).toBe(true);
  });

  it('rejects an invalid pattern', () => {
    expect(isValidRegex('(')).toBe(false);
  });
});

describe('compileFilter', () => {
  it('returns the neutral filter only for an empty search', () => {
    expect(compileFilter('', false, false)).toBe(NO_FILTER);
    expect(compileFilter('   ', false, false)).not.toBe(NO_FILTER);
  });

  it('preserves the search text exactly as typed', () => {
    const filter = compileFilter('  Error  ', false, false);
    expect(filter.kind).toBe('substring');
    expect(filter.raw).toBe('  Error  ');
    expect(filter.needle).toBe('  error  ');
    expect(filter.caseSensitive).toBe(false);
    expect(filter.regex).toBeNull();
  });

  it('matches a needle that includes surrounding whitespace', () => {
    const filter = compileFilter('Error  ', false, false);
    expect(filter.kind).toBe('substring');
    expect(rendered(highlight('an Error  occurred', filter))).toBe('an [Error  ]occurred');
    expect(highlight('an Error occurred', filter)).toEqual([
      { text: 'an Error occurred', hit: false },
    ]);
  });

  it('keeps the original case for a case-sensitive substring filter', () => {
    const filter = compileFilter('Error', false, true);
    expect(filter.needle).toBe('Error');
    expect(filter.caseSensitive).toBe(true);
  });

  it('compiles a case-insensitive global regular expression', () => {
    const filter = compileFilter('user=\\d+', true, false);
    expect(filter.kind).toBe('regex');
    expect(filter.regex?.flags).toBe('gi');
    expect(filter.regex?.test('USER=42')).toBe(true);
  });

  it('compiles a case-sensitive global regular expression', () => {
    const filter = compileFilter('ERROR', true, true);
    expect(filter.regex?.flags).toBe('g');
    expect(filter.regex?.test('error')).toBe(false);
    expect(filter.regex?.test('ERROR')).toBe(true);
  });

  it('falls back to the neutral filter for an invalid regular expression', () => {
    expect(compileFilter('(', true, false)).toBe(NO_FILTER);
  });
});

describe('highlight', () => {
  it('returns the whole message as one plain segment without a filter', () => {
    expect(highlight('hello', NO_FILTER)).toEqual([{ text: 'hello', hit: false }]);
  });

  it('marks every case-insensitive substring occurrence', () => {
    const filter = compileFilter('error', false, false);
    expect(rendered(highlight('Error and ERROR', filter))).toBe('[Error] and [ERROR]');
  });

  it('respects case sensitivity for substrings', () => {
    const filter = compileFilter('Error', false, true);
    expect(rendered(highlight('error Error', filter))).toBe('error [Error]');
  });

  it('marks every regular expression match', () => {
    const filter = compileFilter('\\d+', true, true);
    expect(rendered(highlight('a1b22c', filter))).toBe('a[1]b[22]c');
  });

  it('terminates on a zero-length regular expression match', () => {
    const filter = compileFilter('a*', true, true);
    const segments = highlight('bab', filter);
    expect(rendered(segments)).toBe('b[a]b');
  });

  it('bounds the work for a very large number of matches', () => {
    const filter = compileFilter('a', true, true);
    const segments = highlight('a'.repeat(1000), filter);
    expect(segments).toHaveLength(402);
    expect(segments.at(-1)?.text).toBe('a'.repeat(599));
  });

  it('returns a plain segment when a substring needle is empty', () => {
    const filter = { ...compileFilter('x', false, false), needle: '' };
    expect(highlight('anything', filter)).toEqual([{ text: 'anything', hit: false }]);
  });
});
