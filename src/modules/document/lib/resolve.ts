import type {
  ListRef,
  NumDef,
  NumLevel,
  ParaLook,
  RunLook,
  StyleInfo,
  WordDocument,
} from "./types";

/** The style tables a paragraph is resolved against. */
export type Tables = {
  styles: ReadonlyMap<string, StyleInfo>;
  nums: ReadonlyMap<string, NumDef>;
  defaultStyle: string;
};

export function tablesOf(doc: WordDocument): Tables {
  return {
    styles: new Map(doc.styles.map((s) => [s.id, s])),
    nums: new Map((doc.numbering ?? []).map((n) => [n.id, n])),
    defaultStyle: doc.defaultStyle,
  };
}

const EMPTY_STYLE: StyleInfo = { id: "", name: "", para: {}, run: {} };

export function styleOf(tables: Tables, id: string): StyleInfo {
  return (
    tables.styles.get(id) ??
    tables.styles.get(tables.defaultStyle) ??
    EMPTY_STYLE
  );
}

function defined<T extends object>(o: T): Partial<T> {
  const out: Partial<T> = {};
  for (const key of Object.keys(o) as (keyof T)[])
    if (o[key] !== undefined) out[key] = o[key];
  return out;
}

export type ResolvedParagraph = {
  heading?: number;
  look: ParaLook;
  run: RunLook;
};

/**
 * A paragraph's layout as Word layers it: style, then the list level's
 * indents, then direct formatting.
 */
export function resolveParagraph(
  tables: Tables,
  style: string,
  num: ListRef | undefined | null,
  direct: ParaLook,
): ResolvedParagraph {
  const info = styleOf(tables, style);
  const level = num ? levelOf(tables, num) : undefined;
  const look: ParaLook = { ...info.para };
  if (level?.indentLeft !== undefined) look.indentLeft = level.indentLeft;
  if (level?.indentFirst !== undefined) look.indentFirst = level.indentFirst;
  Object.assign(look, defined(direct));
  return { heading: info.heading, look, run: info.run };
}

export function levelOf(tables: Tables, num: ListRef): NumLevel | undefined {
  return tables.nums.get(num.id)?.levels[Math.min(Math.max(num.level, 0), 8)];
}

// ---------------------------------------------------------------- numbering

function roman(n: number): string {
  if (n <= 0 || n >= 4000) return String(n);
  const table: [number, string][] = [
    [1000, "m"],
    [900, "cm"],
    [500, "d"],
    [400, "cd"],
    [100, "c"],
    [90, "xc"],
    [50, "l"],
    [40, "xl"],
    [10, "x"],
    [9, "ix"],
    [5, "v"],
    [4, "iv"],
    [1, "i"],
  ];
  let out = "";
  for (const [value, digits] of table) {
    while (n >= value) {
      out += digits;
      n -= value;
    }
  }
  return out;
}

/** Word's letter numbering repeats the letter: a..z, aa..zz, aaa... */
function letters(n: number): string {
  if (n <= 0) return String(n);
  const letter = String.fromCharCode(97 + ((n - 1) % 26));
  return letter.repeat(Math.min(Math.floor((n - 1) / 26) + 1, 16));
}

export function formatNumber(n: number, format: string): string {
  switch (format) {
    case "lowerLetter":
      return letters(n);
    case "upperLetter":
      return letters(n).toUpperCase();
    case "lowerRoman":
      return roman(n);
    case "upperRoman":
      return roman(n).toUpperCase();
    case "decimalZero":
      return n < 10 ? `0${n}` : String(n);
    default:
      return String(n);
  }
}

/**
 * Counts list items in document order. Each list instance keeps its own
 * counters; a level restarts when a shallower level of the same list moves
 * on, as in Word.
 */
export function createListCounter(tables: Tables) {
  const counters = new Map<string, (number | undefined)[]>();
  return (num: ListRef): string | null => {
    const def = tables.nums.get(num.id);
    if (!def) return null;
    const l = Math.min(Math.max(num.level, 0), 8);
    const level = def.levels[l];
    if (!level) return null;
    let c = counters.get(num.id);
    if (!c) {
      c = new Array(9).fill(undefined);
      counters.set(num.id, c);
    }
    c[l] = c[l] === undefined ? level.start : (c[l] as number) + 1;
    for (let deeper = l + 1; deeper < 9; deeper++) c[deeper] = undefined;
    if (level.format === "none") return null;
    if (level.format === "bullet") return level.text;
    const counts = c;
    return level.text.replace(/%([1-9])/g, (_, d: string) => {
      const i = Number(d) - 1;
      const at = def.levels[i];
      return formatNumber(counts[i] ?? at?.start ?? 1, at?.format ?? "decimal");
    });
  };
}
