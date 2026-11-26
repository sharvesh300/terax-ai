import type { Mark, Node as PMNode } from "prosemirror-model";
import {
  type Block,
  EDITABLE_MARKS,
  type Inline,
  Marks,
  type Paragraph,
  type ParaLook,
  type SaveBlock,
  type SaveInline,
  type WordDocument,
} from "../lib/types";
import type { DocSchema, LockedTable } from "./schema";

const TOGGLES = [
  ["bold", Marks.bold],
  ["italic", Marks.italic],
  ["underline", Marks.underline],
  ["strike", Marks.strike],
] as const;

function directLook(p: Paragraph): ParaLook | null {
  const { align: _align, ...rest } = p;
  const look: ParaLook = {};
  for (const key of [
    "indentLeft",
    "indentRight",
    "indentFirst",
    "spaceBefore",
    "spaceAfter",
    "lineHeight",
    "shade",
    "pageBreakBefore",
  ] as const) {
    if (rest[key] !== undefined)
      (look as Record<string, unknown>)[key] = rest[key];
  }
  return Object.keys(look).length ? look : null;
}

function runMarks(
  schema: DocSchema,
  inline: Extract<Inline, { type: "text" }>,
): Mark[] {
  const marks: Mark[] = [];
  const on = inline.on ?? 0;
  const off = inline.off ?? 0;
  if (inline.link !== undefined)
    marks.push(schema.marks.link.create({ id: inline.link }));
  const extraOn = on & ~EDITABLE_MARKS;
  const extraOff = off & ~EDITABLE_MARKS;
  if (
    inline.src !== undefined ||
    inline.color ||
    inline.highlight ||
    inline.font ||
    extraOn ||
    extraOff
  ) {
    marks.push(
      schema.marks.run.create({
        src: inline.src ?? null,
        color: inline.color ?? null,
        highlight: inline.highlight ?? null,
        font: inline.font ?? null,
        on: extraOn,
        off: extraOff,
      }),
    );
  }
  if (inline.size !== undefined)
    marks.push(schema.marks.size.create({ pt: inline.size }));
  for (const [name, bit] of TOGGLES) {
    if (on & bit) marks.push(schema.marks[name].create({ on: true }));
    else if (off & bit) marks.push(schema.marks[name].create({ on: false }));
  }
  if (on & Marks.superscript)
    marks.push(schema.marks.vert.create({ pos: "super" }));
  else if (on & Marks.subscript)
    marks.push(schema.marks.vert.create({ pos: "sub" }));
  else if (off & (Marks.superscript | Marks.subscript))
    marks.push(schema.marks.vert.create({ pos: "base" }));
  return marks;
}

function inlineNodes(schema: DocSchema, inlines: readonly Inline[]): PMNode[] {
  const out: PMNode[] = [];
  for (const inline of inlines) {
    switch (inline.type) {
      case "text":
        if (inline.text)
          out.push(schema.text(inline.text, runMarks(schema, inline)));
        break;
      case "tab":
        out.push(schema.nodes.tab.create());
        break;
      case "break":
        out.push(schema.nodes.hard_break.create({ page: !!inline.page }));
        break;
      default:
        if (inline.src !== undefined)
          out.push(schema.nodes.raw.create({ src: inline.src, inline }));
    }
  }
  return out;
}

/**
 * The model as an editor document. Blocks the editor cannot change become
 * `locked` atoms that render from the model (kept in `locked`).
 */
export function toEditorDoc(
  schema: DocSchema,
  doc: WordDocument,
  locked: LockedTable,
): PMNode {
  let key = 0;
  const lock = (block: Block, src: number) => {
    locked.set(++key, block);
    return schema.nodes.locked.create({ src, key });
  };
  const block = (b: Block): PMNode | null => {
    if (b.src === undefined) return null;
    if (b.type === "paragraph") {
      if (b.locked) return lock(b, b.src);
      return schema.nodes.paragraph.create(
        {
          src: b.src,
          style: b.style,
          align: b.align ?? null,
          num: b.num ?? null,
          direct: directLook(b),
        },
        inlineNodes(schema, b.inlines),
      );
    }
    if (b.type === "group" || b.locked) return lock(b, b.src);
    const rows = b.rows.map((row) =>
      schema.nodes.row.create(
        { header: !!row.header },
        row.cells.map((cell) => {
          const content = cell.blocks
            .map(block)
            .filter((n): n is PMNode => n !== null);
          return (
            schema.nodes.cell.createAndFill(
              {
                src: cell.src,
                colspan: cell.colSpan ?? 1,
                rowspan: cell.rowSpan ?? 1,
                shade: cell.shade ?? null,
                bordered: !!b.bordered,
              },
              content,
            ) ??
            schema.nodes.cell.create(
              { src: cell.src },
              schema.nodes.paragraph.create(),
            )
          );
        }),
      ),
    );
    return schema.nodes.table.create(
      { src: b.src, colWidths: b.colWidths ?? null, bordered: !!b.bordered },
      rows,
    );
  };
  const content = doc.blocks.map(block).filter((n): n is PMNode => n !== null);
  const node = schema.nodes.doc.createAndFill(null, content);
  if (!node) throw new Error("This document's structure cannot be edited.");
  node.check();
  return node;
}

function textInline(node: PMNode): SaveInline {
  let on = 0;
  let off = 0;
  let src: number | undefined;
  let link: number | undefined;
  let size: number | undefined;
  for (const mark of node.marks) {
    const name = mark.type.name;
    const toggle = TOGGLES.find(([n]) => n === name);
    if (toggle) {
      if (mark.attrs.on) on |= toggle[1];
      else off |= toggle[1];
    } else if (name === "vert") {
      if (mark.attrs.pos === "super") on |= Marks.superscript;
      else if (mark.attrs.pos === "sub") on |= Marks.subscript;
      else off |= Marks.superscript | Marks.subscript;
    } else if (name === "run") {
      if (mark.attrs.src !== null) src = mark.attrs.src;
    } else if (name === "link") link = mark.attrs.id;
    else if (name === "size") size = mark.attrs.pt;
  }
  const out: SaveInline = { type: "text", text: node.text ?? "" };
  if (src !== undefined) out.src = src;
  if (on) out.on = on;
  if (off) out.off = off;
  if (link !== undefined) out.link = link;
  if (size !== undefined) out.size = size;
  return out;
}

function saveBlock(node: PMNode): SaveBlock | null {
  switch (node.type.name) {
    case "paragraph": {
      const inlines: SaveInline[] = [];
      node.forEach((child) => {
        if (child.isText) inlines.push(textInline(child));
        else if (child.type.name === "tab") inlines.push({ type: "tab" });
        else if (child.type.name === "hard_break")
          inlines.push(
            child.attrs.page
              ? { type: "break", page: true }
              : { type: "break" },
          );
        else if (child.type.name === "raw")
          inlines.push({ type: "raw", src: child.attrs.src });
        else if (child.type.name === "picture") {
          const { staged, width, height, alt } = child.attrs;
          inlines.push(
            alt
              ? { type: "image", staged, width, height, alt }
              : { type: "image", staged, width, height },
          );
        }
      });
      const out: SaveBlock = {
        type: "paragraph",
        style: node.attrs.style,
        inlines,
      };
      if (node.attrs.src !== null) out.src = node.attrs.src;
      if (node.attrs.align) out.align = node.attrs.align;
      if (node.attrs.num) out.num = node.attrs.num;
      return out;
    }
    case "locked":
      return { type: "locked", src: node.attrs.src };
    case "table": {
      const rows: { cells: { src: number; blocks: SaveBlock[] }[] }[] = [];
      node.forEach((row) => {
        const cells: { src: number; blocks: SaveBlock[] }[] = [];
        row.forEach((cell) => {
          const blocks: SaveBlock[] = [];
          cell.forEach((child) => {
            const b = saveBlock(child);
            if (b) blocks.push(b);
          });
          cells.push({ src: cell.attrs.src, blocks });
        });
        rows.push({ cells });
      });
      return { type: "table", src: node.attrs.src, rows };
    }
    default:
      return null;
  }
}

/** The editor document in the form `docx_save` takes. */
export function fromEditorDoc(doc: PMNode): SaveBlock[] {
  const out: SaveBlock[] = [];
  doc.forEach((node) => {
    const b = saveBlock(node);
    if (b) out.push(b);
  });
  return out;
}
