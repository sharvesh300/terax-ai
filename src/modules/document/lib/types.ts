/**
 * The document model `docx_open` returns. Mirrors
 * `src-tauri/src/modules/docx/model.rs`: sizes are points, colours are
 * `#rrggbb`, and absent fields take their defaults.
 *
 * Formatting is layered as Word stores it: a paragraph names its style
 * (`WordDocument.styles`) and carries only direct overrides; a run carries
 * only what its character style and direct formatting add. `src` fields are
 * offsets into `word/document.xml` that a save uses to find what each block,
 * run or link came from.
 */

export const Marks = {
  bold: 1,
  italic: 1 << 1,
  underline: 1 << 2,
  strike: 1 << 3,
  superscript: 1 << 4,
  subscript: 1 << 5,
  smallCaps: 1 << 6,
  caps: 1 << 7,
  inserted: 1 << 8,
  deleted: 1 << 9,
} as const;

/** The toggles the editor sets. */
export const EDITABLE_MARKS =
  Marks.bold |
  Marks.italic |
  Marks.underline |
  Marks.strike |
  Marks.superscript |
  Marks.subscript;

export type Page = { width: number; marginLeft: number; marginRight: number };

export type Align = "left" | "center" | "right" | "justify";

export type ParaLook = {
  align?: Align;
  indentLeft?: number;
  indentRight?: number;
  /** Negative for a hanging indent. */
  indentFirst?: number;
  spaceBefore?: number;
  spaceAfter?: number;
  lineHeight?: number;
  shade?: string;
  pageBreakBefore?: boolean;
};

export type RunLook = {
  marks?: number;
  size?: number;
  color?: string;
  highlight?: string;
  font?: string;
};

export type ListRef = { id: string; level: number };

export type StyleInfo = {
  id: string;
  name: string;
  heading?: number;
  next?: string;
  para: ParaLook;
  run: RunLook;
  num?: ListRef;
};

export type NumLevel = {
  format: string;
  text: string;
  start: number;
  indentLeft?: number;
  indentFirst?: number;
};

export type NumDef = { id: string; levels: NumLevel[] };

export type Link = { id: number; href?: string };

export type Run = {
  type: "text";
  text: string;
  on?: number;
  off?: number;
  size?: number;
  color?: string;
  highlight?: string;
  font?: string;
  link?: number;
  src?: number;
};

export type Image = {
  type: "image";
  part: string;
  width: number;
  height: number;
  alt?: string;
  src?: number;
};

export type Inline =
  | Run
  | { type: "break"; page?: boolean }
  | { type: "tab" }
  | Image
  | { type: "noteRef"; mark: string; src?: number }
  | { type: "opaque"; label: string; text?: string; src?: number };

export type Paragraph = ParaLook & {
  type: "paragraph";
  src?: number;
  locked?: boolean;
  style: string;
  num?: ListRef;
  inlines: Inline[];
};

export type Cell = {
  src?: number;
  colSpan?: number;
  rowSpan?: number;
  shade?: string;
  blocks: Block[];
};

export type Table = {
  type: "table";
  src?: number;
  locked?: boolean;
  colWidths?: number[];
  bordered?: boolean;
  rows: { header?: boolean; cells: Cell[] }[];
};

export type Group = { type: "group"; src?: number; blocks: Block[] };

export type Block = Paragraph | Table | Group;

export type Note = { mark: string; endnote?: boolean; blocks: Block[] };

export type WordDocument = {
  page: Page;
  defaultSize: number;
  defaultStyle: string;
  styles: StyleInfo[];
  numbering?: NumDef[];
  blocks: Block[];
  notes?: Note[];
  links?: Link[];
  truncated?: boolean;
};

export type DocxOpenResult =
  | {
      kind: "ready";
      document: WordDocument;
      mtime: number;
      size: number;
      hash: string;
      editable: boolean;
    }
  | { kind: "unsupported"; reason: "legacy" | "notWord" }
  | { kind: "tooLarge"; size: number; limit: number };

/** What the editor sends to `docx_save` (see `save.rs`). */
export type SaveInline =
  | {
      type: "text";
      text: string;
      src?: number;
      on?: number;
      off?: number;
      link?: number;
      /** Points; absent inherits the style's size. */
      size?: number;
    }
  | { type: "tab" }
  | { type: "break"; page?: boolean }
  | { type: "raw"; src: number }
  /** A picture inserted in the editor, sized in points. */
  | {
      type: "image";
      staged: string;
      width: number;
      height: number;
      alt?: string;
    };

export type SaveBlock =
  | {
      type: "paragraph";
      src?: number;
      style: string;
      align?: Align;
      num?: ListRef;
      inlines: SaveInline[];
    }
  | {
      type: "table";
      src: number;
      rows: { cells: { src: number; blocks: SaveBlock[] }[] }[];
    }
  | { type: "locked"; src: number };

/** A picture staged for insertion (`docx_stage_image*`), sized in pixels. */
export type StagedImage = {
  id: string;
  width: number;
  height: number;
  mime: string;
};

export type DocxSaveResult =
  | { kind: "saved"; open: DocxOpenResult }
  | { kind: "conflict"; overwrite: boolean };
