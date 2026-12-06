import { describe, expect, it } from 'vitest';

import stylesheet from '../app.css?raw';

/** Red, green, blue (0 to 255) and alpha (0 to 1). */
type Rgba = readonly [number, number, number, number];

const THEMES = ['dark', 'light'] as const;
type Theme = (typeof THEMES)[number];

/** WCAG 2.2 AA: normal text (1.4.3). */
const TEXT_MIN = 4.5;
/** WCAG 2.2 AAA: body and heading text carry the most reading time. */
const BODY_TEXT_MIN = 7;
/** WCAG 2.2 AA: control boundaries, indicators, and meaningful graphics (1.4.11). */
const GRAPHIC_MIN = 3;

const SURFACES = ['bg', 'bg-elev', 'surface', 'surface-2'] as const;

/** A surface, optionally with a translucent token composited on top of it. */
interface Backdrop {
  base: string;
  layer?: string;
}

interface Pairing {
  role: string;
  fg: string;
  backdrops: Backdrop[];
  min: number;
}

const plain = (names: readonly string[]): Backdrop[] => names.map((base) => ({ base }));

/** Every surface a line of reading text can sit on, including a striped row. */
const TEXT_BACKDROPS: Backdrop[] = [...plain(SURFACES), { base: 'surface', layer: 'row-alt' }];

const PAIRINGS: Pairing[] = [
  {
    role: 'body text',
    fg: 'text',
    backdrops: [...TEXT_BACKDROPS, { base: 'surface', layer: 'hit' }],
    min: BODY_TEXT_MIN,
  },
  {
    role: 'strong text',
    fg: 'text-strong',
    backdrops: [...TEXT_BACKDROPS, { base: 'surface', layer: 'hit' }],
    min: BODY_TEXT_MIN,
  },
  { role: 'secondary text', fg: 'muted', backdrops: TEXT_BACKDROPS, min: TEXT_MIN },
  { role: 'tertiary text', fg: 'muted-dim', backdrops: TEXT_BACKDROPS, min: TEXT_MIN },
  {
    role: 'accent text',
    fg: 'accent',
    backdrops: [
      ...TEXT_BACKDROPS,
      { base: 'bg-elev', layer: 'accent-soft' },
      { base: 'surface', layer: 'accent-soft' },
    ],
    min: TEXT_MIN,
  },
  {
    role: 'text on a solid accent fill',
    fg: 'accent-ink',
    backdrops: plain(['accent', 'accent-hover']),
    min: TEXT_MIN,
  },
  { role: 'error text', fg: 'error', backdrops: plain(SURFACES), min: TEXT_MIN },
  {
    role: 'warning text',
    fg: 'warn',
    backdrops: [
      ...plain(SURFACES),
      { base: 'bg-elev', layer: 'warn-soft' },
      { base: 'surface', layer: 'warn-soft' },
    ],
    min: TEXT_MIN,
  },
  { role: 'stderr rail', fg: 'stderr', backdrops: TEXT_BACKDROPS, min: GRAPHIC_MIN },
  { role: 'debug rail', fg: 'debug', backdrops: TEXT_BACKDROPS, min: GRAPHIC_MIN },
  { role: 'input boundary', fg: 'border-control', backdrops: plain(SURFACES), min: GRAPHIC_MIN },
  { role: 'hovered boundary', fg: 'border-strong', backdrops: plain(SURFACES), min: GRAPHIC_MIN },
  {
    role: 'selected boundary',
    fg: 'accent-line',
    backdrops: [
      ...plain(SURFACES),
      { base: 'bg-elev', layer: 'accent-soft' },
      { base: 'surface', layer: 'accent-soft' },
    ],
    min: GRAPHIC_MIN,
  },
  { role: 'focus indicator', fg: 'focus', backdrops: plain(SURFACES), min: GRAPHIC_MIN },
  { role: 'status dot', fg: 'accent', backdrops: plain(SURFACES), min: GRAPHIC_MIN },
  { role: 'meter fill', fg: 'accent', backdrops: plain(['surface-3']), min: GRAPHIC_MIN },
  { role: 'meter fill', fg: 'warn', backdrops: plain(['surface-3']), min: GRAPHIC_MIN },
  { role: 'meter fill', fg: 'error', backdrops: plain(['surface-3']), min: GRAPHIC_MIN },
];

/** Neutral and ink tokens stay tinted; pure black and white are stock values. */
const TINTED_TOKENS = [
  'bg',
  'bg-elev',
  'surface',
  'surface-2',
  'surface-3',
  'text',
  'text-strong',
  'accent-ink',
] as const;

function declarationsOf(theme: Theme): Map<string, string> {
  const block = new RegExp(`\\[data-theme="${theme}"\\]\\s*\\{([^}]*)\\}`).exec(stylesheet);
  if (!block) throw new Error(`app.css has no [data-theme="${theme}"] block`);
  const declarations = new Map<string, string>();
  for (const match of block[1].matchAll(/--([\w-]+)\s*:\s*([^;]+);/g)) {
    declarations.set(match[1], match[2].trim());
  }
  return declarations;
}

const TOKENS: Record<Theme, Map<string, string>> = {
  dark: declarationsOf('dark'),
  light: declarationsOf('light'),
};

/** Split on commas that are not inside parentheses. */
function splitTopLevel(input: string): string[] {
  const parts: string[] = [];
  let depth = 0;
  let start = 0;
  for (let index = 0; index < input.length; index += 1) {
    const char = input[index];
    if (char === '(') depth += 1;
    else if (char === ')') depth -= 1;
    else if (char === ',' && depth === 0) {
      parts.push(input.slice(start, index).trim());
      start = index + 1;
    }
  }
  parts.push(input.slice(start).trim());
  return parts;
}

function functionArguments(expression: string, name: string): string {
  return expression.slice(name.length + 1, expression.lastIndexOf(')'));
}

/** Resolves the color syntax app.css uses: hex, rgb(a), transparent, var(), and srgb color-mix(). */
function parseColor(expression: string, theme: Theme): Rgba {
  const value = expression.trim();

  if (value === 'transparent') return [0, 0, 0, 0];

  const hex = /^#([0-9a-f]{6})$/i.exec(value);
  if (hex) {
    const channels = [0, 2, 4].map((offset) => parseInt(hex[1].slice(offset, offset + 2), 16));
    return [channels[0], channels[1], channels[2], 1];
  }

  if (value.startsWith('var(')) {
    return resolveToken(functionArguments(value, 'var').trim().replace(/^--/, ''), theme);
  }

  if (value.startsWith('rgba(') || value.startsWith('rgb(')) {
    const name = value.startsWith('rgba(') ? 'rgba' : 'rgb';
    const parts = splitTopLevel(functionArguments(value, name)).map(Number);
    return [parts[0], parts[1], parts[2], parts[3] ?? 1];
  }

  if (value.startsWith('color-mix(')) {
    const [space, first, second] = splitTopLevel(functionArguments(value, 'color-mix'));
    if (space !== 'in srgb') throw new Error(`Unsupported color space: ${space}`);
    const stop = (argument: string): { color: Rgba; percent: number | null } => {
      const match = /^(.+?)\s+([\d.]+)%$/.exec(argument);
      return match
        ? { color: parseColor(match[1], theme), percent: Number(match[2]) }
        : { color: parseColor(argument, theme), percent: null };
    };
    const a = stop(first);
    const b = stop(second);
    const weightA = (a.percent ?? 100 - (b.percent ?? 50)) / 100;
    const weightB = 1 - weightA;
    const alpha = a.color[3] * weightA + b.color[3] * weightB;
    if (alpha === 0) return [0, 0, 0, 0];
    const channel = (index: 0 | 1 | 2): number =>
      (a.color[index] * a.color[3] * weightA + b.color[index] * b.color[3] * weightB) / alpha;
    return [channel(0), channel(1), channel(2), alpha];
  }

  throw new Error(`Unsupported color expression: ${expression}`);
}

function resolveToken(name: string, theme: Theme): Rgba {
  const expression = TOKENS[theme].get(name);
  if (expression === undefined) throw new Error(`--${name} is not defined for the ${theme} theme`);
  return parseColor(expression, theme);
}

/** Composites a translucent color over an opaque one. */
function over(top: Rgba, bottom: Rgba): Rgba {
  const alpha = top[3];
  return [
    top[0] * alpha + bottom[0] * (1 - alpha),
    top[1] * alpha + bottom[1] * (1 - alpha),
    top[2] * alpha + bottom[2] * (1 - alpha),
    1,
  ];
}

function relativeLuminance(color: Rgba): number {
  const linear = (channel: number): number => {
    const value = channel / 255;
    return value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * linear(color[0]) + 0.7152 * linear(color[1]) + 0.0722 * linear(color[2]);
}

/** WCAG 2 contrast ratio of an opaque or translucent foreground on an opaque background. */
function contrastRatio(foreground: Rgba, background: Rgba): number {
  const first = relativeLuminance(over(foreground, background));
  const second = relativeLuminance(background);
  return (Math.max(first, second) + 0.05) / (Math.min(first, second) + 0.05);
}

function backdropColor(backdrop: Backdrop, theme: Theme): Rgba {
  const base = resolveToken(backdrop.base, theme);
  return backdrop.layer === undefined ? base : over(resolveToken(backdrop.layer, theme), base);
}

function describeBackdrop(backdrop: Backdrop): string {
  return backdrop.layer === undefined ? backdrop.base : `${backdrop.layer} over ${backdrop.base}`;
}

describe('contrast helpers', () => {
  it('measures black on white as 21:1 and identical colors as 1:1', () => {
    expect(contrastRatio([0, 0, 0, 1], [255, 255, 255, 1])).toBeCloseTo(21, 5);
    expect(contrastRatio([90, 90, 90, 1], [90, 90, 90, 1])).toBeCloseTo(1, 5);
  });

  it('composites a translucent foreground over its backdrop before measuring', () => {
    const half: Rgba = [0, 0, 0, 0.5];
    const solid = over(half, [255, 255, 255, 1]);
    expect(contrastRatio(half, [255, 255, 255, 1])).toBeCloseTo(
      contrastRatio(solid, [255, 255, 255, 1]),
      10,
    );
  });

  it('resolves a color-mix against transparent into the same color with partial alpha', () => {
    const [red, green, blue, alpha] = parseColor('color-mix(in srgb, #7ccf73 14%, transparent)', 'dark');
    expect(red).toBeCloseTo(124, 8);
    expect(green).toBeCloseTo(207, 8);
    expect(blue).toBeCloseTo(115, 8);
    expect(alpha).toBeCloseTo(0.14, 10);
  });
});

describe('palette tokens', () => {
  it('defines the same tokens in both themes', () => {
    expect([...TOKENS.dark.keys()].sort()).toEqual([...TOKENS.light.keys()].sort());
  });

  describe.each(THEMES)('%s theme', (theme) => {
    it.each(TINTED_TOKENS)('keeps --%s tinted instead of pure black or white', (name) => {
      const [red, green, blue] = resolveToken(name, theme);
      expect([red, green, blue]).not.toEqual([0, 0, 0]);
      expect([red, green, blue]).not.toEqual([255, 255, 255]);
    });

    for (const pairing of PAIRINGS) {
      for (const backdrop of pairing.backdrops) {
        it(`${pairing.role}: --${pairing.fg} on ${describeBackdrop(backdrop)} reaches ${pairing.min}:1`, () => {
          const ratio = contrastRatio(
            resolveToken(pairing.fg, theme),
            backdropColor(backdrop, theme),
          );
          expect(ratio).toBeGreaterThanOrEqual(pairing.min);
        });
      }
    }
  });
});

describe('color literals', () => {
  const COLOR_LITERAL = /#[0-9a-fA-F]{3,8}\b|\brgba?\(|\bhsla?\(|\boklch\(|\boklab\(/g;

  it('stay inside the two theme blocks of app.css', () => {
    const outsideThemes = stylesheet.replace(/\[data-theme="(?:dark|light)"\]\s*\{[^}]*\}/g, '');
    expect(outsideThemes.match(COLOR_LITERAL) ?? []).toEqual([]);
  });

  const components = import.meta.glob<string>('../**/*.svelte', {
    query: '?raw',
    import: 'default',
    eager: true,
  });

  it.each(Object.entries(components))('stay out of %s so every color is themed', (_path, source) => {
    expect(source.match(COLOR_LITERAL) ?? []).toEqual([]);
  });
});
