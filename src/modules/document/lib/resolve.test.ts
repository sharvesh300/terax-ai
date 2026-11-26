import { describe, expect, it } from "vitest";
import {
  createListCounter,
  formatNumber,
  resolveParagraph,
  type Tables,
  tablesOf,
} from "./resolve";
import type { NumLevel, WordDocument } from "./types";

const level = (
  format: string,
  text: string,
  extra: Partial<NumLevel> = {},
): NumLevel => ({
  format,
  text,
  start: 1,
  ...extra,
});

const doc: WordDocument = {
  page: { width: 612, marginLeft: 72, marginRight: 72 },
  defaultSize: 11,
  defaultStyle: "Normal",
  styles: [
    {
      id: "Normal",
      name: "Normal",
      para: { spaceAfter: 8 },
      run: { size: 11 },
    },
    {
      id: "ListParagraph",
      name: "List Paragraph",
      para: { indentLeft: 72, spaceAfter: 0 },
      run: { size: 11 },
      num: { id: "1", level: 0 },
    },
  ],
  numbering: [
    {
      id: "1",
      levels: [
        level("decimal", "%1.", { indentLeft: 36, indentFirst: -18 }),
        level("lowerLetter", "%1.%2)"),
        ...Array.from({ length: 7 }, () => level("decimal", "")),
      ],
    },
    {
      id: "2",
      levels: [level("bullet", "•"), ...Array(8).fill(level("none", ""))],
    },
    { id: "3", levels: [level("upperRoman", "%1.", { start: 4 })] },
  ],
  blocks: [],
};

const tables: Tables = tablesOf(doc);

describe("resolveParagraph", () => {
  it("layers style, then list level indents, then direct formatting", () => {
    const plain = resolveParagraph(tables, "Normal", undefined, {});
    expect(plain.look).toEqual({ spaceAfter: 8 });
    const item = resolveParagraph(
      tables,
      "ListParagraph",
      { id: "1", level: 0 },
      {},
    );
    expect(item.look).toEqual({
      indentLeft: 36,
      indentFirst: -18,
      spaceAfter: 0,
    });
    const direct = resolveParagraph(
      tables,
      "ListParagraph",
      { id: "1", level: 0 },
      {
        indentLeft: 10,
        align: "center",
        spaceAfter: undefined,
      },
    );
    expect(direct.look).toMatchObject({
      indentLeft: 10,
      align: "center",
      spaceAfter: 0,
    });
    // An unknown style falls back to the default.
    expect(resolveParagraph(tables, "Nope", undefined, {}).look).toEqual({
      spaceAfter: 8,
    });
  });
});

describe("list counting", () => {
  it("numbers nested levels and restarts deeper ones", () => {
    const next = createListCounter(tables);
    const seq = [0, 1, 1, 0, 1].map((l) => next({ id: "1", level: l }));
    expect(seq).toEqual(["1.", "1.a)", "1.b)", "2.", "2.a)"]);
    expect(next({ id: "2", level: 0 })).toBe("•");
    expect(next({ id: "2", level: 1 })).toBeNull();
    expect(next({ id: "3", level: 0 })).toBe("IV.");
    expect(next({ id: "9", level: 0 })).toBeNull();
  });

  it("formats numbers like Word", () => {
    expect(formatNumber(4, "upperRoman")).toBe("IV");
    expect(formatNumber(1994, "lowerRoman")).toBe("mcmxciv");
    expect(formatNumber(27, "lowerLetter")).toBe("aa");
    expect(formatNumber(3, "decimalZero")).toBe("03");
  });
});
