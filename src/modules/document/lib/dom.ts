import {
  cssText,
  linkMap,
  markerWidth,
  PX_PER_PT,
  paragraphCss,
  runCss,
} from "./layout";
import {
  createListCounter,
  resolveParagraph,
  type Tables,
  tablesOf,
} from "./resolve";
import type {
  Block,
  Image,
  Inline,
  Link,
  Paragraph,
  Table,
  WordDocument,
} from "./types";

/**
 * Plain DOM rendering of the model, shared by the virtualized view and the
 * editor (for the parts it shows but does not edit). Builds elements
 * directly: a chunk of a few dozen blocks costs no framework work.
 */
export type RenderCtx = {
  tables: Tables;
  links: ReadonlyMap<number, Link>;
  /** URL of an image part, or undefined while the grant is pending. */
  imageUrl: (part: string) => string | undefined;
  /** List markers, counted once over the whole document. */
  markers: WeakMap<Paragraph, string>;
};

/** Counts list markers in document order (tables and groups included). */
export function computeMarkers(
  blocks: readonly Block[],
  tables: Tables,
): WeakMap<Paragraph, string> {
  const next = createListCounter(tables);
  const out = new WeakMap<Paragraph, string>();
  const walk = (list: readonly Block[]) => {
    for (const block of list) {
      if (block.type === "paragraph") {
        if (block.num) {
          const marker = next(block.num);
          if (marker !== null) out.set(block, marker);
        }
      } else if (block.type === "group") walk(block.blocks);
      else
        for (const row of block.rows)
          for (const cell of row.cells) walk(cell.blocks);
    }
  };
  walk(blocks);
  return out;
}

export function renderContext(
  doc: WordDocument,
  imageUrl: RenderCtx["imageUrl"],
): RenderCtx {
  const tables = tablesOf(doc);
  return {
    tables,
    links: linkMap(doc.links),
    imageUrl,
    markers: computeMarkers(doc.blocks, tables),
  };
}

const HEADINGS = ["h1", "h2", "h3", "h4", "h5", "h6"] as const;

function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  className?: string,
  css?: string,
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (css) node.style.cssText = css;
  return node;
}

export function pageBreak(): HTMLElement {
  const node = el("span", "my-3 block border-t border-dashed border-black/20");
  node.setAttribute("aria-hidden", "true");
  node.contentEditable = "false";
  return node;
}

export function imageElement(image: Image, ctx: RenderCtx): HTMLElement {
  const width = image.width * PX_PER_PT;
  const height = image.height * PX_PER_PT;
  const src = ctx.imageUrl(image.part);
  if (!src) {
    const box = el(
      "span",
      "inline-block max-w-full bg-black/5 align-bottom",
      `width:${width}px;aspect-ratio:${width} / ${height}`,
    );
    box.setAttribute("role", "img");
    box.setAttribute("aria-label", image.alt || "Image");
    return box;
  }
  const img = el(
    "img",
    "inline-block h-auto max-w-full align-bottom",
    `aspect-ratio:${width} / ${height}`,
  );
  img.src = src;
  img.alt = image.alt ?? "";
  if (image.alt) img.title = image.alt;
  img.width = Math.round(width);
  img.height = Math.round(height);
  img.loading = "lazy";
  img.decoding = "async";
  img.draggable = false;
  return img;
}

/** An inline the text model does not hold: picture, note mark or chip. */
export function atomElement(inline: Inline, ctx: RenderCtx): HTMLElement {
  switch (inline.type) {
    case "image":
      return imageElement(inline, ctx);
    case "noteRef": {
      const sup = el("sup", "text-[0.65em] leading-none");
      sup.title = `Note ${inline.mark}`;
      sup.textContent = inline.mark;
      return sup;
    }
    case "opaque": {
      const chip = el(
        "span",
        "mx-px inline rounded-sm border border-black/15 bg-black/[0.04] px-1 text-[0.9em] text-black/70",
      );
      chip.title = inline.text || inline.label;
      const label = el(
        "span",
        "text-[0.85em] font-medium uppercase tracking-wide text-black/45",
      );
      label.textContent = inline.label;
      chip.append(label);
      if (inline.text) {
        const text = el("span", "ml-1");
        text.textContent = inline.text;
        chip.append(text);
      }
      return chip;
    }
    default:
      return el("span");
  }
}

function renderInline(parent: HTMLElement, inline: Inline, ctx: RenderCtx) {
  switch (inline.type) {
    case "text": {
      const link =
        inline.link !== undefined ? ctx.links.get(inline.link) : undefined;
      const css = cssText(runCss({ ...inline, linked: link !== undefined }));
      if (link) {
        const a = el("a", "underline decoration-1 underline-offset-2", css);
        if (link.href) {
          a.href = link.href;
          a.dataset.href = link.href;
          a.rel = "noreferrer";
        }
        a.textContent = inline.text;
        parent.append(a);
      } else if (css) {
        const span = el("span", undefined, css);
        span.textContent = inline.text;
        parent.append(span);
      } else parent.append(inline.text);
      return;
    }
    case "break":
      parent.append(inline.page ? pageBreak() : el("br"));
      return;
    case "tab":
      parent.append(el("span", "inline-block w-[36pt]"));
      return;
    default:
      parent.append(atomElement(inline, ctx));
  }
}

/** The element a paragraph renders as, without its content. */
export function paragraphShell(
  p: Pick<Paragraph, "style" | "num"> & Partial<Paragraph>,
  ctx: Pick<RenderCtx, "tables">,
) {
  const resolved = resolveParagraph(ctx.tables, p.style, p.num, p);
  const tag = resolved.heading
    ? HEADINGS[Math.min(resolved.heading, 6) - 1]
    : "p";
  const node = el(
    tag,
    "min-h-[1lh] whitespace-pre-wrap break-words",
    cssText(paragraphCss(resolved.look, resolved.run)),
  );
  return { node, resolved };
}

export function markerElement(
  text: string,
  look: Parameters<typeof markerWidth>[0],
) {
  const marker = el(
    "span",
    "inline-block whitespace-nowrap",
    `min-width:${markerWidth(look)}pt;text-indent:0`,
  );
  marker.setAttribute("aria-hidden", "true");
  marker.contentEditable = "false";
  marker.textContent = text;
  return marker;
}

function renderParagraph(parent: Node, p: Paragraph, ctx: RenderCtx) {
  if (p.pageBreakBefore) parent.appendChild(pageBreak());
  const { node, resolved } = paragraphShell(p, ctx);
  const marker = ctx.markers.get(p);
  if (marker !== undefined) node.append(markerElement(marker, resolved.look));
  for (const inline of p.inlines) renderInline(node, inline, ctx);
  if (!node.childNodes.length) node.append(el("br"));
  parent.appendChild(node);
}

function renderTable(parent: Node, table: Table, ctx: RenderCtx) {
  const widths = table.colWidths?.filter((w) => w > 0) ?? [];
  const total = widths.reduce((a, b) => a + b, 0);
  const wrap = el("div", "my-1 max-w-full overflow-x-auto");
  const node = el(
    "table",
    "border-collapse",
    `table-layout:${widths.length ? "fixed" : "auto"};${total ? `width:${total}pt;` : ""}max-width:100%`,
  );
  if (widths.length) {
    const group = el("colgroup");
    for (const w of widths) group.append(el("col", undefined, `width:${w}pt`));
    node.append(group);
  }
  const body = el("tbody");
  const border = table.bordered ? "1px solid #000" : "1px solid transparent";
  for (const row of table.rows) {
    const tr = el("tr");
    for (const cell of row.cells) {
      const td = el(
        "td",
        "align-top",
        `border:${border};padding:0 5.4pt;${cell.shade ? `background-color:${cell.shade}` : ""}`,
      );
      if (cell.colSpan) td.colSpan = cell.colSpan;
      if (cell.rowSpan) td.rowSpan = cell.rowSpan;
      const inner = el("div", "flex flex-col");
      renderBlocks(inner, cell.blocks, ctx);
      td.append(inner);
      tr.append(td);
    }
    body.append(tr);
  }
  node.append(body);
  wrap.append(node);
  parent.appendChild(wrap);
}

export function renderBlock(parent: Node, block: Block, ctx: RenderCtx) {
  if (block.type === "paragraph") renderParagraph(parent, block, ctx);
  else if (block.type === "table") renderTable(parent, block, ctx);
  else {
    const group = el("div", "flex flex-col");
    renderBlocks(group, block.blocks, ctx);
    parent.appendChild(group);
  }
}

export function renderBlocks(
  parent: Node,
  blocks: readonly Block[],
  ctx: RenderCtx,
) {
  for (const block of blocks) renderBlock(parent, block, ctx);
}

/** Clicks on a link in rendered content open it in the browser. */
export function linkTarget(event: MouseEvent): string | null {
  const target = event.target as Element | null;
  const anchor = target?.closest?.("a[data-href]") as HTMLAnchorElement | null;
  return anchor?.dataset.href ?? null;
}
