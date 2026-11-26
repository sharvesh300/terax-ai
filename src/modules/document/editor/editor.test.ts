import { EditorState, TextSelection } from "prosemirror-state";
import { describe, expect, it } from "vitest";
import { renderContext } from "../lib/dom";
import {
  type Block,
  Marks,
  type SaveBlock,
  type WordDocument,
} from "../lib/types";
import {
  currentFontSize,
  enter,
  indentList,
  insertPictures,
  pictureSize,
  setFontSize,
  stepFontSize,
  listActive,
  setAlign,
  setStyle,
  toggle,
  toggleActive,
  toggleList,
} from "./commands";
import { fromEditorDoc, toEditorDoc } from "./convert";
import { createSchema, type LockedTable } from "./schema";

const locked: Block = {
  type: "paragraph",
  src: 40,
  locked: true,
  style: "Normal",
  inlines: [{ type: "text", text: "Page 1" }],
};

const fixture: WordDocument = {
  page: { width: 612, marginLeft: 72, marginRight: 72 },
  defaultSize: 11,
  defaultStyle: "Normal",
  styles: [
    { id: "Normal", name: "Normal", para: {}, run: {} },
    {
      id: "Heading1",
      name: "heading 1",
      heading: 1,
      next: "Normal",
      para: { align: "center" },
      run: { marks: Marks.bold, size: 16 },
    },
    {
      id: "ListParagraph",
      name: "List Paragraph",
      para: { indentLeft: 36 },
      run: {},
      num: { id: "1", level: 0 },
    },
  ],
  numbering: [
    { id: "1", levels: [{ format: "decimal", text: "%1.", start: 1 }] },
    { id: "2", levels: [{ format: "bullet", text: "•", start: 1 }] },
  ],
  links: [{ id: 24, href: "https://terax.app" }],
  blocks: [
    {
      type: "paragraph",
      src: 10,
      style: "Heading1",
      inlines: [{ type: "text", text: "Title", src: 11 }],
    },
    {
      type: "paragraph",
      src: 20,
      style: "Normal",
      align: "justify",
      spaceAfter: 6,
      inlines: [
        { type: "text", text: "Hello ", src: 21, font: "Georgia" },
        { type: "text", text: "world", src: 22, on: Marks.bold | Marks.caps },
        { type: "text", text: " link", src: 23, link: 24 },
        {
          type: "image",
          part: "word/media/a.png",
          width: 10,
          height: 10,
          src: 25,
        },
        { type: "tab" },
        { type: "break" },
      ],
    },
    {
      type: "paragraph",
      src: 30,
      style: "ListParagraph",
      num: { id: "1", level: 0 },
      inlines: [{ type: "text", text: "One", src: 31 }],
    },
    locked,
    {
      type: "table",
      src: 50,
      bordered: true,
      rows: [
        {
          cells: [
            {
              src: 51,
              blocks: [
                {
                  type: "paragraph",
                  src: 52,
                  style: "Normal",
                  inlines: [{ type: "text", text: "A", src: 56 }],
                },
              ],
            },
            {
              src: 53,
              blocks: [
                { type: "table", src: 55, locked: true, rows: [] },
                { type: "paragraph", src: 54, style: "Normal", inlines: [] },
              ],
            },
          ],
        },
      ],
    },
    { type: "group", src: 60, blocks: [] },
  ],
};

function setup() {
  const ctx = renderContext(fixture, () => undefined);
  const lockedTable: LockedTable = new Map();
  const schema = createSchema(ctx, lockedTable, (id) => `staged:${id}`);
  const doc = toEditorDoc(schema, fixture, lockedTable);
  return {
    tables: ctx.tables,
    state: EditorState.create({ doc }),
    lockedTable,
  };
}

const expected: SaveBlock[] = [
  {
    type: "paragraph",
    src: 10,
    style: "Heading1",
    inlines: [{ type: "text", text: "Title", src: 11 }],
  },
  {
    type: "paragraph",
    src: 20,
    style: "Normal",
    align: "justify",
    inlines: [
      { type: "text", text: "Hello ", src: 21 },
      // Caps is kept on the run (the file keeps it); only editor toggles are sent.
      { type: "text", text: "world", src: 22, on: Marks.bold },
      { type: "text", text: " link", src: 23, link: 24 },
      { type: "raw", src: 25 },
      { type: "tab" },
      { type: "break" },
    ],
  },
  {
    type: "paragraph",
    src: 30,
    style: "ListParagraph",
    num: { id: "1", level: 0 },
    inlines: [{ type: "text", text: "One", src: 31 }],
  },
  { type: "locked", src: 40 },
  {
    type: "table",
    src: 50,
    rows: [
      {
        cells: [
          {
            src: 51,
            blocks: [
              {
                type: "paragraph",
                src: 52,
                style: "Normal",
                inlines: [{ type: "text", text: "A", src: 56 }],
              },
            ],
          },
          {
            src: 53,
            blocks: [
              { type: "locked", src: 55 },
              { type: "paragraph", src: 54, style: "Normal", inlines: [] },
            ],
          },
        ],
      },
    ],
  },
  { type: "locked", src: 60 },
];

/** Position just inside the start of the paragraph whose text starts with `text`. */
function textPos(state: EditorState, text: string): number {
  let found = -1;
  state.doc.descendants((node, pos) => {
    if (found >= 0) return false;
    if (node.type.name === "paragraph" && node.textContent.startsWith(text)) {
      found = pos + 1;
      return false;
    }
    return true;
  });
  if (found < 0) throw new Error(`no paragraph starting with ${text}`);
  return found;
}

function select(state: EditorState, from: number, to = from) {
  return state.apply(
    state.tr.setSelection(TextSelection.create(state.doc, from, to)),
  );
}

function run(
  state: EditorState,
  command: (
    s: EditorState,
    d?: (tr: import("prosemirror-state").Transaction) => void,
  ) => boolean,
) {
  let next = state;
  const ok = command(state, (tr) => {
    next = state.apply(tr);
  });
  expect(ok).toBe(true);
  return next;
}

describe("editor model", () => {
  it("round-trips an untouched document to what the save expects", () => {
    const { state, lockedTable } = setup();
    expect(fromEditorDoc(state.doc)).toEqual(expected);
    expect(lockedTable.size).toBe(3);
  });

  it("un-bolds a heading with an explicit off, and inherits again on the second toggle", () => {
    const { state, tables } = setup();
    const at = textPos(state, "Title");
    let s = select(state, at, at + 5);
    expect(toggleActive(s, tables, "bold")).toBe(true);
    s = run(s, toggle(tables, "bold"));
    expect(
      (fromEditorDoc(s.doc)[0] as { inlines: unknown[] }).inlines[0],
    ).toEqual({
      type: "text",
      text: "Title",
      src: 11,
      off: Marks.bold,
    });
    s = run(s, toggle(tables, "bold"));
    expect(fromEditorDoc(s.doc)[0]).toEqual(expected[0]);
  });

  it("bolds part of body text, splitting the run but keeping its source", () => {
    const { state, tables } = setup();
    const at = textPos(state, "Hello");
    const s = run(select(state, at, at + 2), toggle(tables, "bold"));
    const inlines = (fromEditorDoc(s.doc)[1] as { inlines: unknown[] }).inlines;
    expect(inlines.slice(0, 2)).toEqual([
      { type: "text", text: "He", src: 21, on: Marks.bold },
      { type: "text", text: "llo ", src: 21 },
    ]);
  });

  it("changes styles, swapping a list that came from the old style", () => {
    const { state, tables } = setup();
    let s = run(
      select(state, textPos(state, "One")),
      setStyle(tables, "Normal"),
    );
    expect(fromEditorDoc(s.doc)[2]).toMatchObject({ style: "Normal" });
    expect(fromEditorDoc(s.doc)[2]).not.toHaveProperty("num");
    s = run(select(s, textPos(s, "Hello")), setStyle(tables, "ListParagraph"));
    expect(fromEditorDoc(s.doc)[1]).toMatchObject({
      style: "ListParagraph",
      num: { id: "1", level: 0 },
    });
  });

  it("sets alignment only where it differs from the style", () => {
    const { state, tables } = setup();
    const s = run(
      select(state, textPos(state, "Title")),
      setAlign(tables, "center"),
    );
    expect(fromEditorDoc(s.doc)[0]).not.toHaveProperty("align");
    const r = run(select(s, textPos(s, "Title")), setAlign(tables, "right"));
    expect(fromEditorDoc(r.doc)[0]).toMatchObject({ align: "right" });
  });

  it("toggles lists, reusing a list of the same kind, and changes levels", () => {
    const { state, tables } = setup();
    const at = textPos(state, "Hello");
    let s = run(select(state, at), toggleList(tables, "number"));
    expect(fromEditorDoc(s.doc)[1]).toMatchObject({
      num: { id: "1", level: 0 },
    });
    s = run(select(s, at), indentList(1));
    expect(fromEditorDoc(s.doc)[1]).toMatchObject({
      num: { id: "1", level: 1 },
    });
    s = run(select(s, at), toggleList(tables, "bullet"));
    expect(fromEditorDoc(s.doc)[1]).toMatchObject({
      num: { id: "2", level: 1 },
    });
    expect(listActive(select(s, at), tables, "bullet")).toBe(true);
    s = run(select(s, at), toggleList(tables, "bullet"));
    expect(fromEditorDoc(s.doc)[1]).not.toHaveProperty("num");
  });

  it("starts the style's next paragraph after a heading and leaves empty list items", () => {
    const { state, tables } = setup();
    const end = textPos(state, "Title") + 5;
    let s = run(select(state, end), enter(tables));
    const blocks = fromEditorDoc(s.doc);
    // The new paragraph keeps the heading as its template but takes Normal.
    expect(blocks[1]).toEqual({
      type: "paragraph",
      src: 10,
      style: "Normal",
      inlines: [],
    });
    const item = textPos(s, "One") + 3;
    s = run(select(s, item), enter(tables));
    expect(fromEditorDoc(s.doc)[4]).toMatchObject({
      num: { id: "1", level: 0 },
      inlines: [],
    });
    s = run(s, enter(tables));
    expect(fromEditorDoc(s.doc)[4]).not.toHaveProperty("num");
  });

  it("reads, sets and steps font sizes against the paragraph style", () => {
    const { state, tables } = setup();
    const at = textPos(state, "Title");
    let s = select(state, at, at + 5);
    expect(currentFontSize(s, tables, 11)).toBe(16);
    s = run(s, setFontSize(tables, 20, 11));
    expect(fromEditorDoc(s.doc)[0]).toMatchObject({
      inlines: [{ text: "Title", size: 20 }],
    });
    expect(currentFontSize(s, tables, 11)).toBe(20);
    // Back to the style's own size: the run inherits again.
    s = run(s, setFontSize(tables, 16, 11));
    expect(fromEditorDoc(s.doc)[0]).toEqual(expected[0]);
    // Normal has no size of its own: the document default applies.
    const body = textPos(s, "Hello");
    s = run(select(s, body, body + 2), stepFontSize(tables, 1, 11));
    expect(currentFontSize(s, tables, 11)).toBe(12);
    expect(currentFontSize(select(s, body, body + 4), tables, 11)).toBeNull();
  });

  it("sizes and inserts staged pictures", () => {
    expect(pictureSize(800, 400, 468)).toEqual({ width: 468, height: 234 });
    expect(pictureSize(100, 50, 468)).toEqual({ width: 75, height: 37.5 });
    const { state } = setup();
    const at = textPos(state, "Hello");
    const s = run(
      select(state, at),
      insertPictures([{ staged: "s1", width: 75, height: 37.5 }]),
    );
    const inlines = (fromEditorDoc(s.doc)[1] as { inlines: unknown[] }).inlines;
    expect(inlines[0]).toEqual({
      type: "image",
      staged: "s1",
      width: 75,
      height: 37.5,
    });
  });
});
