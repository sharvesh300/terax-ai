import { describe, expect, it } from "vitest";
import {
  chunkBlocks,
  fitZoom,
  fontStack,
  hasImages,
  markerWidth,
  paragraphCss,
  runCss,
} from "./layout";
import { type Block, Marks, type Paragraph } from "./types";

const para = (text: string, extra: Partial<Paragraph> = {}): Paragraph => ({
  type: "paragraph",
  style: "Normal",
  inlines: [{ type: "text", text }],
  ...extra,
});

describe("runCss", () => {
  it("writes only what the run sets over its paragraph", () => {
    expect(runCss({})).toEqual({});
    expect(
      runCss({
        on: Marks.bold | Marks.italic | Marks.underline | Marks.strike,
        size: 14,
        color: "#ff0000",
        font: "Georgia",
      }),
    ).toEqual({
      "font-weight": "700",
      "font-style": "italic",
      "text-decoration-line": "underline line-through",
      "font-size": "14pt",
      color: "#ff0000",
      "font-family": '"Georgia", serif',
    });
  });

  it("turns off what the paragraph style turns on", () => {
    expect(runCss({ off: Marks.bold | Marks.italic })).toEqual({
      "font-weight": "400",
      "font-style": "normal",
    });
  });

  it("shrinks super and subscript and colours tracked changes and links", () => {
    expect(runCss({ on: Marks.superscript, size: 12 })).toMatchObject({
      "vertical-align": "super",
      "font-size": "7.8pt",
    });
    expect(runCss({ on: Marks.deleted })).toMatchObject({
      "text-decoration-line": "line-through",
      color: "#cf222e",
    });
    expect(runCss({ linked: true })).toEqual({ color: "#0b57d0" });
    expect(runCss({ linked: true, color: "#123456" })).toEqual({
      color: "#123456",
    });
  });
});

describe("paragraphCss", () => {
  it("applies Word indents and spacing and the style's run look", () => {
    expect(
      paragraphCss(
        { indentLeft: 36, indentFirst: -18, spaceAfter: 8, align: "justify" },
        { marks: Marks.bold, size: 16, color: "#2f5496", font: "Calibri" },
      ),
    ).toEqual({
      "margin-top": "0pt",
      "margin-bottom": "8pt",
      "padding-left": "36pt",
      "text-indent": "-18pt",
      "text-align": "justify",
      "font-weight": "700",
      "font-style": "normal",
      "font-size": "16pt",
      color: "#2f5496",
      "font-family": '"Calibri", ui-sans-serif, system-ui, sans-serif',
    });
    expect(markerWidth({ indentFirst: -18 })).toBe(18);
    expect(markerWidth({})).toBe(18);
  });

  it("picks a fallback family of the same kind", () => {
    expect(fontStack(undefined)).toBe("sans-serif");
    expect(fontStack("Courier New")).toBe(
      '"Courier New", ui-monospace, monospace',
    );
  });
});

describe("chunkBlocks", () => {
  it("splits by weight and count and covers every block once", () => {
    const blocks: Block[] = Array.from({ length: 100 }, (_, i) =>
      para("x".repeat(i % 7 === 0 ? 5000 : 50)),
    );
    const chunks = chunkBlocks(blocks, 6000, 40);
    expect(chunks[0].start).toBe(0);
    expect(chunks[chunks.length - 1].end).toBe(100);
    for (let i = 1; i < chunks.length; i++)
      expect(chunks[i].start).toBe(chunks[i - 1].end);
    for (const c of chunks) {
      expect(c.end - c.start).toBeLessThanOrEqual(40);
      if (c.end - c.start > 1) expect(c.weight).toBeLessThanOrEqual(6000);
    }
    expect(chunkBlocks([])).toEqual([]);
  });
});

it("detects images inside tables and groups", () => {
  const image: Paragraph = {
    type: "paragraph",
    style: "Normal",
    inlines: [{ type: "image", part: "word/media/a.png", width: 1, height: 1 }],
  };
  const table: Block = {
    type: "table",
    rows: [{ cells: [{ blocks: [image] }] }],
  };
  expect(hasImages([para("x")])).toBe(false);
  expect(hasImages([para("x"), table])).toBe(true);
  expect(hasImages([{ type: "group", blocks: [image] }])).toBe(true);
});

it("fits the page to the pane without enlarging it", () => {
  expect(fitZoom(612, 2000)).toBe(1);
  expect(fitZoom(612, 408)).toBe(0.5);
  expect(fitZoom(612, 10)).toBe(0.25);
  expect(fitZoom(612, 0)).toBe(1);
});
