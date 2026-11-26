import { type MarkSpec, type NodeSpec, Schema } from "prosemirror-model";
import { cssText, runCss } from "../lib/layout";
import {
  atomElement,
  pageBreak,
  paragraphShell,
  type RenderCtx,
  renderBlock,
} from "../lib/dom";
import { type Block, type Inline, Marks, type ParaLook } from "../lib/types";

/**
 * The editor's schema for one document. It closes over the document's style
 * tables (paragraph look follows its style) and over the blocks it shows but
 * does not edit (`locked`, rendered from the model).
 *
 * Toggle marks are tri-state like Word's direct formatting: a `bold` mark
 * with `on: false` turns off bold the paragraph style gives; no mark
 * inherits it. `run` carries the original run (its properties are kept on
 * save) and the overrides the editor shows but does not change.
 */
export type LockedTable = Map<number, Block>;

function json(dom: HTMLElement, key: string): Record<string, unknown> | null {
  const raw = dom.getAttribute(key);
  if (!raw) return null;
  try {
    const value = JSON.parse(raw);
    return value && typeof value === "object" ? value : null;
  } catch {
    return null;
  }
}

function toggleMark(bit: number, tags: string[], data: string): MarkSpec {
  return {
    attrs: { on: { default: true } },
    parseDOM: [
      {
        tag: `span[${data}]`,
        getAttrs: (dom) => ({
          on: (dom as HTMLElement).getAttribute(data) !== "0",
        }),
      },
      ...tags.map((tag) => ({ tag, attrs: { on: true } })),
    ],
    toDOM: (mark) => [
      "span",
      {
        [data]: mark.attrs.on ? "1" : "0",
        style: cssText(runCss(mark.attrs.on ? { on: bit } : { off: bit })),
      },
      0,
    ],
  };
}

export function createSchema(
  ctx: RenderCtx,
  locked: LockedTable,
  /** URL a staged (inserted, unsaved) picture is shown from. */
  stagedUrl: (id: string) => string,
) {
  const paragraph: NodeSpec = {
    group: "block cellblock",
    content: "inline*",
    attrs: {
      src: { default: null },
      style: { default: ctx.tables.defaultStyle },
      align: { default: null },
      num: { default: null },
      /** Direct layout the editor keeps but does not change. */
      direct: { default: null },
    },
    parseDOM: [
      {
        tag: "[data-p]",
        getAttrs: (dom) => {
          const attrs = json(dom as HTMLElement, "data-p");
          return attrs ? { ...attrs } : {};
        },
      },
      { tag: "p" },
      ...["h1", "h2", "h3"].map((tag, i) => ({
        tag,
        getAttrs: () => {
          const id = [...ctx.tables.styles.values()].find(
            (s) => s.heading === i + 1 && /^heading/i.test(s.name),
          )?.id;
          return id ? { style: id } : {};
        },
      })),
    ],
    toDOM: (node) => {
      const direct = (node.attrs.direct ?? {}) as ParaLook;
      const { node: shell } = paragraphShell(
        {
          style: node.attrs.style,
          num: node.attrs.num ?? undefined,
          ...direct,
          align: node.attrs.align ?? undefined,
        },
        ctx,
      );
      return [
        shell.tagName.toLowerCase(),
        {
          class: shell.className,
          style: shell.style.cssText,
          "data-p": JSON.stringify(node.attrs),
        },
        0,
      ];
    },
  };

  const locked_: NodeSpec = {
    group: "block cellblock",
    atom: true,
    selectable: true,
    attrs: { src: { default: null }, key: { default: null } },
    parseDOM: [
      {
        tag: "div[data-locked]",
        getAttrs: (dom) => {
          const attrs = json(dom as HTMLElement, "data-locked");
          return attrs &&
            typeof attrs.src === "number" &&
            locked.has(attrs.key as number)
            ? attrs
            : false;
        },
      },
    ],
    toDOM: (node) => {
      const wrap = document.createElement("div");
      wrap.className = "terax-doc-locked flex flex-col";
      wrap.contentEditable = "false";
      wrap.dataset.locked = JSON.stringify(node.attrs);
      wrap.title =
        "Kept as it is: this part has fields, tracked changes or other content the editor does not change. It can be moved or deleted.";
      const block = locked.get(node.attrs.key);
      if (block) renderBlock(wrap, block, ctx);
      return wrap;
    },
  };

  const schema = new Schema({
    nodes: {
      doc: { content: "block+" },
      paragraph,
      locked: locked_,
      table: {
        group: "block",
        content: "row+",
        isolating: true,
        attrs: {
          src: { default: null },
          colWidths: { default: null },
          bordered: { default: false },
        },
        toDOM: (node) => {
          const widths: number[] = (node.attrs.colWidths ?? []).filter(
            (w: number) => w > 0,
          );
          const total = widths.reduce((a, b) => a + b, 0);
          return [
            "div",
            { class: "my-1 max-w-full overflow-x-auto" },
            [
              "table",
              {
                class: "border-collapse",
                style: `table-layout:${widths.length ? "fixed" : "auto"};${total ? `width:${total}pt;` : ""}max-width:100%`,
              },
              [
                "colgroup",
                ...widths.map((w) => ["col", { style: `width:${w}pt` }]),
              ],
              ["tbody", 0],
            ],
          ];
        },
      },
      row: {
        content: "cell+",
        attrs: { header: { default: false } },
        toDOM: () => ["tr", 0],
      },
      cell: {
        content: "cellblock* paragraph",
        isolating: true,
        attrs: {
          src: { default: null },
          colspan: { default: 1 },
          rowspan: { default: 1 },
          shade: { default: null },
          bordered: { default: false },
        },
        toDOM: (node) => [
          "td",
          {
            colspan: node.attrs.colspan,
            rowspan: node.attrs.rowspan,
            class: "align-top",
            style: `border:${node.attrs.bordered ? "1px solid #000" : "1px solid transparent"};padding:0 5.4pt;${node.attrs.shade ? `background-color:${node.attrs.shade}` : ""}`,
          },
          ["div", { class: "flex flex-col" }, 0],
        ],
      },
      text: { group: "inline" },
      tab: {
        group: "inline",
        inline: true,
        atom: true,
        parseDOM: [{ tag: "span[data-tab]" }],
        toDOM: () => [
          "span",
          { "data-tab": "", class: "inline-block w-[36pt]" },
        ],
      },
      hard_break: {
        group: "inline",
        inline: true,
        selectable: false,
        attrs: { page: { default: false } },
        parseDOM: [{ tag: "br" }],
        toDOM: (node) => (node.attrs.page ? pageBreak() : ["br"]),
      },
      /** A picture inserted here and not saved yet (sized in points). */
      picture: {
        group: "inline",
        inline: true,
        atom: true,
        draggable: true,
        attrs: {
          staged: {},
          width: {},
          height: {},
          alt: { default: "" },
        },
        parseDOM: [
          {
            tag: "img[data-staged]",
            getAttrs: (dom) => {
              const el = dom as HTMLImageElement;
              const width = Number(el.dataset.width);
              const height = Number(el.dataset.height);
              return el.dataset.staged && width > 0 && height > 0
                ? { staged: el.dataset.staged, width, height, alt: el.alt }
                : false;
            },
          },
        ],
        toDOM: (node) => {
          const img = document.createElement("img");
          img.src = stagedUrl(node.attrs.staged);
          img.alt = node.attrs.alt;
          img.dataset.staged = node.attrs.staged;
          img.dataset.width = String(node.attrs.width);
          img.dataset.height = String(node.attrs.height);
          img.draggable = true;
          img.className = "inline-block h-auto max-w-full align-bottom";
          img.style.width = `${node.attrs.width}pt`;
          img.style.aspectRatio = `${node.attrs.width} / ${node.attrs.height}`;
          return img;
        },
      },
      raw: {
        group: "inline",
        inline: true,
        atom: true,
        attrs: { src: {}, inline: {} },
        parseDOM: [
          {
            tag: "[data-raw]",
            getAttrs: (dom) => {
              const attrs = json(dom as HTMLElement, "data-raw");
              return attrs && typeof attrs.src === "number" ? attrs : false;
            },
          },
        ],
        toDOM: (node) => {
          const dom = atomElement(node.attrs.inline as Inline, ctx);
          dom.dataset.raw = JSON.stringify(node.attrs);
          dom.contentEditable = "false";
          return dom;
        },
      },
    },
    marks: {
      run: {
        attrs: {
          src: { default: null },
          color: { default: null },
          highlight: { default: null },
          font: { default: null },
          /** Toggles outside the editor's set (caps, small caps). */
          on: { default: 0 },
          off: { default: 0 },
        },
        parseDOM: [
          {
            tag: "span[data-run]",
            getAttrs: (dom) => json(dom as HTMLElement, "data-run") ?? {},
          },
        ],
        toDOM: (mark) => [
          "span",
          {
            "data-run": JSON.stringify(mark.attrs),
            style: cssText(
              runCss({
                on: mark.attrs.on,
                off: mark.attrs.off,
                color: mark.attrs.color ?? undefined,
                highlight: mark.attrs.highlight ?? undefined,
                font: mark.attrs.font ?? undefined,
              }),
            ),
          },
          0,
        ],
      },
      /** Font size in points, where it differs from the paragraph style. */
      size: {
        attrs: { pt: {} },
        parseDOM: [
          {
            tag: "span[data-size]",
            getAttrs: (dom) => {
              const pt = Number((dom as HTMLElement).dataset.size);
              return pt > 0 && pt <= 1638 ? { pt } : false;
            },
          },
        ],
        toDOM: (mark) => [
          "span",
          {
            "data-size": String(mark.attrs.pt),
            style: `font-size:${mark.attrs.pt}pt`,
          },
          0,
        ],
      },
      link: {
        attrs: { id: {} },
        inclusive: false,
        parseDOM: [
          {
            tag: "a[data-link]",
            getAttrs: (dom) => {
              const id = Number((dom as HTMLElement).dataset.link);
              return Number.isFinite(id) ? { id } : false;
            },
          },
        ],
        toDOM: (mark) => [
          "a",
          {
            "data-link": String(mark.attrs.id),
            class: "underline decoration-1 underline-offset-2",
            style: cssText(runCss({ linked: true })),
          },
          0,
        ],
      },
      bold: toggleMark(Marks.bold, ["strong", "b"], "data-b"),
      italic: toggleMark(Marks.italic, ["em", "i"], "data-i"),
      underline: toggleMark(Marks.underline, ["u"], "data-u"),
      strike: toggleMark(Marks.strike, ["s", "strike", "del"], "data-s"),
      vert: {
        attrs: { pos: { default: "super" } },
        excludes: "vert",
        parseDOM: [
          {
            tag: "span[data-v]",
            getAttrs: (dom) => ({ pos: (dom as HTMLElement).dataset.v }),
          },
          { tag: "sup", attrs: { pos: "super" } },
          { tag: "sub", attrs: { pos: "sub" } },
        ],
        toDOM: (mark) => [
          "span",
          {
            "data-v": mark.attrs.pos,
            style: cssText(
              mark.attrs.pos === "base"
                ? { "vertical-align": "baseline" }
                : runCss({
                    on:
                      mark.attrs.pos === "super"
                        ? Marks.superscript
                        : Marks.subscript,
                  }),
            ),
          },
          0,
        ],
      },
    },
  });
  return schema;
}

export type DocSchema = ReturnType<typeof createSchema>;
