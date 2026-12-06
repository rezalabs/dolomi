export type FilterKind = 'none' | 'substring' | 'regex';

/** A compiled search over log text. */
export interface ActiveFilter {
  kind: FilterKind;
  /** The search text exactly as typed. */
  raw: string;
  /** The lowercased needle, for case-insensitive substring search. */
  needle: string;
  caseSensitive: boolean;
  /** A global regular expression, present only for the regex kind. */
  regex: RegExp | null;
}

export const NO_FILTER: ActiveFilter = {
  kind: 'none',
  raw: '',
  needle: '',
  caseSensitive: false,
  regex: null,
};

export function isValidRegex(pattern: string): boolean {
  if (pattern === '') return true;
  try {
    new RegExp(pattern);
    return true;
  } catch {
    return false;
  }
}

export function compileFilter(
  search: string,
  regex: boolean,
  caseSensitive: boolean,
): ActiveFilter {
  // The search is matched exactly as typed. Trimming it would quietly change a
  // query that depends on leading or trailing whitespace.
  if (search === '') return NO_FILTER;
  if (regex) {
    try {
      return {
        kind: 'regex',
        raw: search,
        needle: search,
        caseSensitive,
        regex: new RegExp(search, caseSensitive ? 'g' : 'gi'),
      };
    } catch {
      return NO_FILTER;
    }
  }
  return {
    kind: 'substring',
    raw: search,
    needle: caseSensitive ? search : search.toLowerCase(),
    caseSensitive,
    regex: null,
  };
}

export interface Segment {
  text: string;
  hit: boolean;
}

/** Split a message into highlighted and plain segments for rendering. */
export function highlight(message: string, filter: ActiveFilter): Segment[] {
  if (filter.kind === 'none') return [{ text: message, hit: false }];

  if (filter.kind === 'substring') {
    const { needle } = filter;
    if (needle === '') return [{ text: message, hit: false }];
    const haystack = filter.caseSensitive ? message : message.toLowerCase();
    const segments: Segment[] = [];
    let index = 0;
    for (;;) {
      const found = haystack.indexOf(needle, index);
      if (found === -1) {
        segments.push({ text: message.slice(index), hit: false });
        break;
      }
      if (found > index) segments.push({ text: message.slice(index, found), hit: false });
      segments.push({ text: message.slice(found, found + needle.length), hit: true });
      index = found + needle.length;
    }
    return segments;
  }

  const regex = filter.regex;
  if (!regex) return [{ text: message, hit: false }];
  regex.lastIndex = 0;
  const segments: Segment[] = [];
  let index = 0;
  let match = regex.exec(message);
  while (match !== null) {
    // A zero-length match would loop forever; step past it.
    if (match[0] === '') {
      regex.lastIndex += 1;
      match = regex.exec(message);
      continue;
    }
    if (match.index > index) {
      segments.push({ text: message.slice(index, match.index), hit: false });
    }
    segments.push({ text: match[0], hit: true });
    index = match.index + match[0].length;
    // Bound the work for a pathological pattern on a very long line.
    if (segments.length > 400) break;
    match = regex.exec(message);
  }
  segments.push({ text: message.slice(index), hit: false });
  return segments;
}
