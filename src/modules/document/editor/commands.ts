import { chainCommands, splitBlockAs } from "prosemirror-commands";
import type { MarkType, Node as PMNode } from "prosemirror-model";
import {
  type Command,
  type EditorState,
  Plugin,
  type Transaction,
} from "prosemirror-state";
import { Decoration, DecorationSet } from "prosemirror-view";
import { markerElement } from "../lib/dom";
import {
  createListCounter,
  resolveParagraph,
  styleOf,
  type Tables,
} from "../lib/resolve";
import { type Align, type ListRef, Marks } from "../lib/types";

export type Toggle = "bold" | "italic" | "underline" | "strike";

export const TOGGLE_BITS: Record<Toggle, number> = {
  bold: Marks.bold,
  italic: Marks.italic,
  underline: Marks.underline,
  strike: Marks.strike,
};

type ParaRange = { node: PMNode; pos: number; from: number; to: number };

/** Paragraphs the selection touches, with the part of each it covers. */
export function selectedParagraphs(state: EditorState): ParaRange[] {
  const { from, to } = state.selection;
  const out: ParaRange[] = [];
  state.doc.nodesBetween(from, to, (node, pos) => {
    if (node.type.name === "paragraph") {
      const start = pos + 1;
      const end = pos + 1 + node.content.size;
      out.push({
        node,
        pos,
        from: Math.max(from, start),
        to: Math.min(to, end),
      });
      return false;
    }
    return node.type.name !== "locked";
  });
  return out;
}

function styleBit(tables: Tables, paragraph: PMNode, bit: number): boolean {
  return !!((styleOf(tables, paragraph.attrs.style).run.marks ?? 0) & bit);
}

/** Whether the toggle is in effect: explicit mark, else the paragraph style. */
export function toggleActive(
  state: EditorState,
  tables: Tables,
  name: Toggle,
): boolean {
  const type = state.schema.marks[name] as MarkType;
  const bit = TOGGLE_BITS[name];
  const { empty, $from } = state.selection;
  if (empty) {
    const mark = type.isInSet(state.storedMarks ?? $from.marks());
    if (mark) return mark.attrs.on;
    return (
      $from.parent.type.name === "paragraph" &&
      styleBit(tables, $from.parent, bit)
    );
  }
  let all = true;
  let any = false;
  for (const range of selectedParagraphs(state)) {
    state.doc.nodesBetween(range.from, range.to, (node) => {
      if (!node.isText) return true;
      any = true;
      const mark = type.isInSet(node.marks);
      if (!(mark ? mark.attrs.on : styleBit(tables, range.node, bit)))
        all = false;
      return false;
    });
  }
  return any && all;
}

/**
 * Turns a toggle on or off over the selection. Where the result matches the
 * paragraph style the mark is removed (the run inherits), so a save writes
 * no redundant direct formatting.
 */
export function toggle(tables: Tables, name: Toggle): Command {
  return (state, dispatch) => {
    if (!selectedParagraphs(state).length) return false;
    if (!dispatch) return true;
    const type = state.schema.marks[name] as MarkType;
    const bit = TOGGLE_BITS[name];
    const desired = !toggleActive(state, tables, name);
    const tr = state.tr;
    const { empty, $from } = state.selection;
    if (empty) {
      let marks = type.removeFromSet(state.storedMarks ?? $from.marks());
      if (desired !== styleBit(tables, $from.parent, bit))
        marks = type.create({ on: desired }).addToSet(marks);
      dispatch(tr.setStoredMarks(marks));
      return true;
    }
    for (const range of selectedParagraphs(state)) {
      if (range.from >= range.to) continue;
      tr.removeMark(range.from, range.to, type);
      if (desired !== styleBit(tables, range.node, bit))
        tr.addMark(range.from, range.to, type.create({ on: desired }));
    }
    dispatch(tr.scrollIntoView());
    return true;
  };
}

export function vertActive(state: EditorState, pos: "super" | "sub"): boolean {
  const type = state.schema.marks.vert;
  const { empty, $from, from, to } = state.selection;
  if (empty)
    return type.isInSet(state.storedMarks ?? $from.marks())?.attrs.pos === pos;
  let all = true;
  let any = false;
  state.doc.nodesBetween(from, to, (node) => {
    if (!node.isText) return true;
    any = true;
    if (type.isInSet(node.marks)?.attrs.pos !== pos) all = false;
    return false;
  });
  return any && all;
}

export function vert(pos: "super" | "sub"): Command {
  return (state, dispatch) => {
    if (!selectedParagraphs(state).length) return false;
    if (!dispatch) return true;
    const type = state.schema.marks.vert;
    const on = !vertActive(state, pos);
    const { empty, $from, from, to } = state.selection;
    const tr = state.tr;
    if (empty) {
      let marks = type.removeFromSet(state.storedMarks ?? $from.marks());
      if (on) marks = type.create({ pos }).addToSet(marks);
      dispatch(tr.setStoredMarks(marks));
      return true;
    }
    tr.removeMark(from, to, type);
    if (on) tr.addMark(from, to, type.create({ pos }));
    dispatch(tr.scrollIntoView());
    return true;
  };
}

function sameList(
  a: ListRef | null | undefined,
  b: ListRef | null | undefined,
) {
  return (
    (a?.id ?? null) === (b?.id ?? null) && (a?.level ?? 0) === (b?.level ?? 0)
  );
}

/** The list a paragraph has after its style changes from `from` to `to`:
 * a list the old style gave is replaced by the new style's. */
function numAfterStyle(
  tables: Tables,
  num: ListRef | null,
  from: string,
  to: string,
): ListRef | null {
  if (num && sameList(num, styleOf(tables, from).num))
    return styleOf(tables, to).num ?? null;
  if (!num) return styleOf(tables, to).num ?? null;
  return num;
}

export function setStyle(tables: Tables, id: string): Command {
  return (state, dispatch) => {
    const paragraphs = selectedParagraphs(state);
    if (!paragraphs.length) return false;
    if (!dispatch) return true;
    const tr = state.tr;
    for (const { node, pos } of paragraphs) {
      tr.setNodeMarkup(pos, undefined, {
        ...node.attrs,
        style: id,
        num: numAfterStyle(tables, node.attrs.num, node.attrs.style, id),
      });
    }
    dispatch(tr.scrollIntoView());
    return true;
  };
}

export function currentAlign(state: EditorState, tables: Tables): Align {
  const para = state.selection.$from.parent;
  if (para.type.name !== "paragraph") return "left";
  return (
    para.attrs.align ?? styleOf(tables, para.attrs.style).para.align ?? "left"
  );
}

export function setAlign(tables: Tables, align: Align): Command {
  return (state, dispatch) => {
    const paragraphs = selectedParagraphs(state);
    if (!paragraphs.length) return false;
    if (!dispatch) return true;
    const tr = state.tr;
    for (const { node, pos } of paragraphs) {
      const fromStyle = styleOf(tables, node.attrs.style).para.align ?? "left";
      tr.setNodeMarkup(pos, undefined, {
        ...node.attrs,
        align: align === fromStyle ? null : align,
      });
    }
    dispatch(tr);
    return true;
  };
}

export type ListKind = "bullet" | "number";

export function listKind(
  tables: Tables,
  num: ListRef | null | undefined,
): ListKind | null {
  if (!num) return null;
  const format = tables.nums.get(num.id)?.levels[0]?.format;
  if (!format || format === "none") return null;
  return format === "bullet" ? "bullet" : "number";
}

/** A list of `kind` to put new items in: the nearest one before the
 * selection, else one the document already uses, else any defined. */
function listFor(
  state: EditorState,
  tables: Tables,
  kind: ListKind,
): string | null {
  let before: string | null = null;
  let used: string | null = null;
  const at = state.selection.from;
  state.doc.descendants((node, pos) => {
    if (node.type.name !== "paragraph") return true;
    if (listKind(tables, node.attrs.num) === kind) {
      used ??= node.attrs.num.id;
      if (pos < at) before = node.attrs.num.id;
    }
    return false;
  });
  if (before || used) return before ?? used;
  for (const def of tables.nums.values())
    if (listKind(tables, { id: def.id, level: 0 }) === kind) return def.id;
  return null;
}

export function listActive(
  state: EditorState,
  tables: Tables,
  kind: ListKind,
): boolean {
  const paragraphs = selectedParagraphs(state);
  return (
    paragraphs.length > 0 &&
    paragraphs.every(({ node }) => listKind(tables, node.attrs.num) === kind)
  );
}

export function toggleList(tables: Tables, kind: ListKind): Command {
  return (state, dispatch) => {
    const paragraphs = selectedParagraphs(state);
    if (!paragraphs.length) return false;
    const off = listActive(state, tables, kind);
    const id = off ? null : listFor(state, tables, kind);
    if (!off && !id) return false;
    if (!dispatch) return true;
    const tr = state.tr;
    for (const { node, pos } of paragraphs) {
      tr.setNodeMarkup(pos, undefined, {
        ...node.attrs,
        num: off || !id ? null : { id, level: node.attrs.num?.level ?? 0 },
      });
    }
    dispatch(tr);
    return true;
  };
}

export function indentList(delta: 1 | -1): Command {
  return (state, dispatch) => {
    const items = selectedParagraphs(state).filter(
      ({ node }) => node.attrs.num,
    );
    if (!items.length) return false;
    if (!dispatch) return true;
    const tr = state.tr;
    for (const { node, pos } of items) {
      const level = Math.min(8, Math.max(0, node.attrs.num.level + delta));
      tr.setNodeMarkup(pos, undefined, {
        ...node.attrs,
        num: { ...node.attrs.num, level },
      });
    }
    dispatch(tr);
    return true;
  };
}

export const insertTab: Command = (state, dispatch) => {
  if (state.selection.$from.parent.type.name !== "paragraph") return false;
  dispatch?.(
    state.tr
      .replaceSelectionWith(state.schema.nodes.tab.create())
      .scrollIntoView(),
  );
  return true;
};

export const insertBreak: Command = (state, dispatch) => {
  if (state.selection.$from.parent.type.name !== "paragraph") return false;
  dispatch?.(
    state.tr
      .replaceSelectionWith(state.schema.nodes.hard_break.create())
      .scrollIntoView(),
  );
  return true;
};

/** Enter in an empty list item leaves the list, as in Word. */
const leaveEmptyList: Command = (state, dispatch) => {
  const { $from, empty } = state.selection;
  const para = $from.parent;
  if (
    !empty ||
    para.type.name !== "paragraph" ||
    !para.attrs.num ||
    para.content.size
  )
    return false;
  dispatch?.(
    state.tr.setNodeMarkup($from.before(), undefined, {
      ...para.attrs,
      num: null,
    }),
  );
  return true;
};

/** Backspace at the start of a list item removes its marker first. */
export const unlistAtStart: Command = (state, dispatch) => {
  const { $from, empty } = state.selection;
  const para = $from.parent;
  if (
    !empty ||
    para.type.name !== "paragraph" ||
    !para.attrs.num ||
    $from.parentOffset
  )
    return false;
  dispatch?.(
    state.tr.setNodeMarkup($from.before(), undefined, {
      ...para.attrs,
      num: null,
    }),
  );
  return true;
};

/** Enter: a new paragraph in the style's "next" style when splitting at the
 * end (a heading is followed by body text); otherwise a copy of this one. */
export function enter(tables: Tables): Command {
  return chainCommands(
    leaveEmptyList,
    splitBlockAs((node, atEnd) => {
      if (!atEnd || node.type.name !== "paragraph") return null;
      const next = styleOf(tables, node.attrs.style).next;
      // Like Word, the new paragraph continues this one's style and list.
      if (!next) return { type: node.type, attrs: { ...node.attrs } };
      return {
        type: node.type,
        attrs: {
          ...node.attrs,
          style: next,
          num: numAfterStyle(tables, node.attrs.num, node.attrs.style, next),
          align: null,
          direct: null,
        },
      };
    }),
  );
}

/** List markers as widgets, counted over the whole document on each change. */
export function listMarkers(tables: Tables): Plugin {
  const build = (doc: PMNode) => {
    const next = createListCounter(tables);
    const widgets: Decoration[] = [];
    doc.descendants((node, pos) => {
      if (node.type.name === "locked") return false;
      if (node.type.name !== "paragraph") return true;
      const num = node.attrs.num as ListRef | null;
      if (num) {
        const text = next(num);
        if (text !== null) {
          const look = resolveParagraph(tables, node.attrs.style, num, {
            ...(node.attrs.direct ?? {}),
          }).look;
          widgets.push(
            Decoration.widget(pos + 1, () => markerElement(text, look), {
              side: -1,
              key: `${text}|${look.indentFirst ?? ""}`,
              ignoreSelection: true,
            }),
          );
        }
      }
      return false;
    });
    return DecorationSet.create(doc, widgets);
  };
  return new Plugin({
    state: {
      init: (_, state) => build(state.doc),
      apply: (tr: Transaction, set: DecorationSet) =>
        tr.docChanged ? build(tr.doc) : set,
    },
    props: {
      decorations(state) {
        return this.getState(state);
      },
    },
  });
}

// ---------------------------------------------------------------- font size

/** Sizes the size menu offers and the step commands walk, in points. */
export const FONT_SIZES = [
  8, 9, 10, 10.5, 11, 12, 14, 16, 18, 20, 22, 24, 26, 28, 36, 48, 72,
];

function styleSize(
  tables: Tables,
  paragraph: PMNode,
  fallback: number,
): number {
  return styleOf(tables, paragraph.attrs.style).run.size ?? fallback;
}

/**
 * The size the selection shows, in points: an explicit size, else the
 * paragraph style's. `null` when the selection mixes sizes.
 */
export function currentFontSize(
  state: EditorState,
  tables: Tables,
  fallback: number,
): number | null {
  const type = state.schema.marks.size;
  const { empty, $from } = state.selection;
  if (empty) {
    const mark = type.isInSet(state.storedMarks ?? $from.marks());
    if (mark) return mark.attrs.pt;
    return $from.parent.type.name === "paragraph"
      ? styleSize(tables, $from.parent, fallback)
      : null;
  }
  let size: number | null | undefined;
  for (const range of selectedParagraphs(state)) {
    state.doc.nodesBetween(range.from, range.to, (node) => {
      if (!node.isText) return true;
      const pt =
        type.isInSet(node.marks)?.attrs.pt ??
        styleSize(tables, range.node, fallback);
      size = size === undefined || size === pt ? pt : null;
      return false;
    });
  }
  return size ?? null;
}

/** Sets the font size over the selection; where it equals the paragraph
 * style's size the mark is removed, so the text inherits. */
export function setFontSize(
  tables: Tables,
  pt: number,
  fallback: number,
): Command {
  return (state, dispatch) => {
    if (!(pt > 0 && pt <= 1638) || !selectedParagraphs(state).length)
      return false;
    if (!dispatch) return true;
    const type = state.schema.marks.size;
    const tr = state.tr;
    const { empty, $from } = state.selection;
    if (empty) {
      let marks = type.removeFromSet(state.storedMarks ?? $from.marks());
      if (pt !== styleSize(tables, $from.parent, fallback))
        marks = type.create({ pt }).addToSet(marks);
      dispatch(tr.setStoredMarks(marks));
      return true;
    }
    for (const range of selectedParagraphs(state)) {
      if (range.from >= range.to) continue;
      tr.removeMark(range.from, range.to, type);
      if (pt !== styleSize(tables, range.node, fallback))
        tr.addMark(range.from, range.to, type.create({ pt }));
    }
    dispatch(tr.scrollIntoView());
    return true;
  };
}

/** The next size on the menu's ladder above (`1`) or below (`-1`). */
export function stepSize(current: number, direction: 1 | -1): number {
  if (direction > 0)
    return FONT_SIZES.find((s) => s > current) ?? Math.min(current + 12, 1638);
  return (
    [...FONT_SIZES].reverse().find((s) => s < current) ??
    Math.max(current - 1, 1)
  );
}

export function stepFontSize(
  tables: Tables,
  direction: 1 | -1,
  fallback: number,
): Command {
  return (state, dispatch) => {
    const current = currentFontSize(state, tables, fallback) ?? fallback;
    return setFontSize(
      tables,
      stepSize(current, direction),
      fallback,
    )(state, dispatch);
  };
}

// ---------------------------------------------------------------- pictures

/** Picture size in points from pixels (96 per inch), shrunk to `maxWidth`. */
export function pictureSize(
  widthPx: number,
  heightPx: number,
  maxWidth: number,
): { width: number; height: number } {
  let width = widthPx * 0.75;
  let height = heightPx * 0.75;
  if (width > maxWidth && maxWidth > 0) {
    height = (height * maxWidth) / width;
    width = maxWidth;
  }
  const round = (n: number) => Math.max(1, Math.round(n * 100) / 100);
  return { width: round(width), height: round(height) };
}

/** Inserts pictures at `pos` (default: the selection), in order. */
export function insertPictures(
  pictures: { staged: string; width: number; height: number; alt?: string }[],
  pos?: number,
): Command {
  return (state, dispatch) => {
    const type = state.schema.nodes.picture;
    const at = pos ?? state.selection.from;
    const $at = state.doc.resolve(Math.min(at, state.doc.content.size));
    if (!$at.parent.inlineContent && pos !== undefined) return false;
    if (!pictures.length) return false;
    if (!dispatch) return true;
    const nodes = pictures.map((p) =>
      type.create({
        staged: p.staged,
        width: p.width,
        height: p.height,
        alt: p.alt ?? "",
      }),
    );
    let tr = state.tr;
    if (pos === undefined) {
      tr = tr.replaceSelectionWith(nodes[0]);
      for (const node of nodes.slice(1))
        tr = tr.insert(tr.selection.from, node);
    } else {
      let p = at;
      for (const node of nodes) {
        tr = tr.insert(p, node);
        p += node.nodeSize;
      }
    }
    dispatch(tr.scrollIntoView());
    return true;
  };
}
