import type { Block, Inline, Link, ParaLook, RunLook } from "./types";
import { Marks } from "./types";

/** CSS pixels per point. */
export const PX_PER_PT = 4 / 3;

/** Families commonly substituted on machines without Office fonts. */
const SERIF =
  /times|cambria|georgia|garamond|book antiqua|palatino|baskerville|serif|minion|constantia/i;
const MONO = /courier|consolas|menlo|monaco|mono|lucida console/i;

/** A CSS font stack for a Word font name, with a generic fallback of the
 * same kind. Names are pre-sanitized by the backend (no quotes). */
export function fontStack(name: string | undefined): string {
  const generic = !name
    ? "sans-serif"
    : MONO.test(name)
      ? "ui-monospace, monospace"
      : SERIF.test(name)
        ? "serif"
        : "ui-sans-serif, system-ui, sans-serif";
  return name ? `"${name}", ${generic}` : generic;
}

/** Inline CSS as a property map (kebab-case keys), for DOM and ProseMirror. */
export type Css = Record<string, string>;

export function cssText(css: Css): string {
  let out = "";
  for (const key in css) out += `${key}:${css[key]};`;
  return out;
}

/** What a run sets over its paragraph: toggles on and off, plus values. */
export type RunOverrides = {
  on?: number;
  off?: number;
  size?: number;
  color?: string;
  highlight?: string;
  font?: string;
  /** Rendered as a link (colour when the run sets none). */
  linked?: boolean;
};

export function runCss(run: RunOverrides): Css {
  const on = run.on ?? 0;
  const off = run.off ?? 0;
  const css: Css = {};
  if (on & Marks.bold) css["font-weight"] = "700";
  else if (off & Marks.bold) css["font-weight"] = "400";
  if (on & Marks.italic) css["font-style"] = "italic";
  else if (off & Marks.italic) css["font-style"] = "normal";
  const decorations: string[] = [];
  if (on & (Marks.underline | Marks.inserted)) decorations.push("underline");
  if (on & (Marks.strike | Marks.deleted)) decorations.push("line-through");
  if (decorations.length) css["text-decoration-line"] = decorations.join(" ");
  if (on & Marks.smallCaps) css["font-variant-caps"] = "small-caps";
  else if (off & Marks.smallCaps) css["font-variant-caps"] = "normal";
  if (on & Marks.caps) css["text-transform"] = "uppercase";
  else if (off & Marks.caps) css["text-transform"] = "none";
  if (run.size !== undefined) css["font-size"] = `${run.size}pt`;
  if (on & (Marks.superscript | Marks.subscript)) {
    css["vertical-align"] = on & Marks.superscript ? "super" : "sub";
    css["font-size"] =
      run.size !== undefined
        ? `${Math.round(run.size * 65) / 100}pt`
        : "0.65em";
    css["line-height"] = "0";
  }
  if (run.color) css.color = run.color;
  if (run.highlight) css["background-color"] = run.highlight;
  if (run.font) css["font-family"] = fontStack(run.font);
  // Tracked changes read like Word's simple markup.
  if (on & Marks.inserted) css.color = "#1a7f37";
  if (on & Marks.deleted) css.color = "#cf222e";
  if (run.linked && !run.color && !(on & (Marks.inserted | Marks.deleted)))
    css.color = "#0b57d0";
  return css;
}

/** A paragraph's box plus the run look its text inherits. */
export function paragraphCss(look: ParaLook, run: RunLook): Css {
  const css: Css = {
    "margin-top": `${look.spaceBefore ?? 0}pt`,
    "margin-bottom": `${look.spaceAfter ?? 0}pt`,
  };
  if (look.indentLeft)
    css["padding-left"] = `${Math.max(look.indentLeft, 0)}pt`;
  if (look.indentRight)
    css["padding-right"] = `${Math.max(look.indentRight, 0)}pt`;
  if (look.indentFirst) css["text-indent"] = `${look.indentFirst}pt`;
  if (look.align && look.align !== "left") css["text-align"] = look.align;
  if (look.lineHeight) css["line-height"] = String(look.lineHeight);
  if (look.shade) css["background-color"] = look.shade;
  const m = run.marks ?? 0;
  css["font-weight"] = m & Marks.bold ? "700" : "400";
  css["font-style"] = m & Marks.italic ? "italic" : "normal";
  const decorations: string[] = [];
  if (m & Marks.underline) decorations.push("underline");
  if (m & Marks.strike) decorations.push("line-through");
  if (decorations.length) css["text-decoration-line"] = decorations.join(" ");
  if (m & Marks.smallCaps) css["font-variant-caps"] = "small-caps";
  if (m & Marks.caps) css["text-transform"] = "uppercase";
  if (run.size !== undefined) css["font-size"] = `${run.size}pt`;
  if (run.color) css.color = run.color;
  if (run.font) css["font-family"] = fontStack(run.font);
  return css;
}

/** Width of a list marker box: the hanging indent, so the text that follows
 * starts at the paragraph's left indent as in Word. */
export function markerWidth(look: ParaLook): number {
  return look.indentFirst !== undefined && look.indentFirst < 0
    ? -look.indentFirst
    : 18;
}

export function linkMap(links: readonly Link[] | undefined): Map<number, Link> {
  return new Map((links ?? []).map((l) => [l.id, l]));
}

function inlineWeight(inline: Inline): number {
  switch (inline.type) {
    case "text":
      return inline.text.length;
    case "image":
      return 400;
    default:
      return 1;
  }
}

/** Rough character count of a block, for chunking and size estimates. */
export function blockWeight(block: Block): number {
  if (block.type === "paragraph") {
    let n = 20;
    for (const inline of block.inlines) n += inlineWeight(inline);
    return n;
  }
  if (block.type === "group") {
    let n = 10;
    for (const inner of block.blocks) n += blockWeight(inner);
    return n;
  }
  let n = 40;
  for (const row of block.rows) {
    n += 30;
    for (const cell of row.cells)
      for (const inner of cell.blocks) n += blockWeight(inner);
  }
  return n;
}

export type Chunk = { start: number; end: number; weight: number };

/**
 * Groups consecutive blocks into chunks of at most `maxWeight` characters
 * (and `maxBlocks` blocks), the unit the view virtualizes. A block heavier
 * than the limit gets a chunk of its own.
 */
export function chunkBlocks(
  blocks: readonly Block[],
  maxWeight = 6000,
  maxBlocks = 40,
): Chunk[] {
  const chunks: Chunk[] = [];
  let start = 0;
  let weight = 0;
  for (let i = 0; i < blocks.length; i++) {
    const w = blockWeight(blocks[i]);
    if (i > start && (weight + w > maxWeight || i - start >= maxBlocks)) {
      chunks.push({ start, end: i, weight });
      start = i;
      weight = 0;
    }
    weight += w;
  }
  if (start < blocks.length) chunks.push({ start, end: blocks.length, weight });
  return chunks;
}

/** Estimated rendered height in CSS pixels of a chunk on a page whose text
 * column is `columnPt` wide, before it is measured. */
export function estimateChunkHeight(
  chunk: Chunk,
  columnPt: number,
  sizePt: number,
): number {
  const charsPerLine = Math.max(20, columnPt / (sizePt * 0.5));
  const lines = chunk.weight / charsPerLine + (chunk.end - chunk.start);
  return Math.ceil(lines * sizePt * 1.35 * PX_PER_PT);
}

/** Zoom that fits the page in `available` CSS pixels (never above 1). */
export function fitZoom(pageWidthPt: number, availablePx: number): number {
  const page = pageWidthPt * PX_PER_PT;
  if (availablePx <= 0 || page <= 0) return 1;
  return Math.max(0.25, Math.min(1, availablePx / page));
}

/** Whether any block shows an image, so the view needs a grant. */
export function hasImages(blocks: readonly Block[]): boolean {
  const inBlock = (block: Block): boolean =>
    block.type === "paragraph"
      ? block.inlines.some((inline) => inline.type === "image")
      : block.type === "group"
        ? block.blocks.some(inBlock)
        : block.rows.some((row) =>
            row.cells.some((cell) => cell.blocks.some(inBlock)),
          );
  return blocks.some(inBlock);
}
