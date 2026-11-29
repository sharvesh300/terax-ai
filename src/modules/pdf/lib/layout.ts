/** Page geometry for the PDF view. Sizes are in PDF points at zoom 1. */

export type PageSize = { width: number; height: number };

/** Space between pages and around the column, in CSS pixels. */
export const PAGE_GAP = 12;
/** Largest canvas backing store per page (2^23 px, 32 MiB of RGBA). A page
 * beyond it draws at a lower resolution instead of growing memory. */
export const MAX_CANVAS_PIXELS = 1 << 23;

export const MIN_ZOOM = 0.25;
export const MAX_ZOOM = 5;
const ZOOM_STEPS = [
  0.25, 0.33, 0.5, 0.67, 0.75, 0.9, 1, 1.1, 1.25, 1.5, 1.75, 2, 2.5, 3, 4, 5,
];

/** PDF points are 1/72 in; CSS pixels are 1/96 in. */
export const CSS_PER_POINT = 96 / 72;

export type Zoom = { kind: "fit" } | { kind: "scale"; value: number };

export function clampZoom(value: number): number {
  return Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, value));
}

/** The next preset zoom above (`dir` 1) or below (-1) `current`. */
export function stepZoom(current: number, dir: 1 | -1): number {
  const eps = 1e-3;
  if (dir > 0) return ZOOM_STEPS.find((z) => z > current + eps) ?? MAX_ZOOM;
  return [...ZOOM_STEPS].reverse().find((z) => z < current - eps) ?? MIN_ZOOM;
}

/** Zoom at which the widest page fills `containerWidth`. */
export function fitWidthZoom(
  sizes: readonly PageSize[],
  containerWidth: number,
): number {
  const widest = sizes.reduce((w, s) => Math.max(w, s.width), 0);
  if (widest <= 0 || containerWidth <= 0) return 1;
  return clampZoom((containerWidth - 2 * PAGE_GAP) / (widest * CSS_PER_POINT));
}

export function resolveZoom(
  zoom: Zoom,
  sizes: readonly PageSize[],
  containerWidth: number,
): number {
  return zoom.kind === "fit"
    ? fitWidthZoom(sizes, containerWidth)
    : clampZoom(zoom.value);
}

export type Layout = {
  /** CSS pixel top of each page. */
  tops: number[];
  widths: number[];
  heights: number[];
  totalHeight: number;
  totalWidth: number;
};

export function layoutPages(sizes: readonly PageSize[], zoom: number): Layout {
  const k = zoom * CSS_PER_POINT;
  const tops: number[] = [];
  const widths: number[] = [];
  const heights: number[] = [];
  let y = PAGE_GAP;
  let widest = 0;
  for (const s of sizes) {
    const w = Math.round(s.width * k);
    const h = Math.round(s.height * k);
    tops.push(y);
    widths.push(w);
    heights.push(h);
    widest = Math.max(widest, w);
    y += h + PAGE_GAP;
  }
  return {
    tops,
    widths,
    heights,
    totalHeight: sizes.length ? y : 0,
    totalWidth: widest + 2 * PAGE_GAP,
  };
}

/** Index of the last page whose top is at or above `y` (0 when none). */
export function pageAtOffset(layout: Layout, y: number): number {
  const { tops } = layout;
  let lo = 0;
  let hi = tops.length - 1;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if (tops[mid] <= y) lo = mid;
    else hi = mid - 1;
  }
  return Math.max(0, lo);
}

/** Pages intersecting the viewport, widened by `overscan` CSS pixels each
 * way. Empty (`[0, -1]`) for a document without pages. */
export function visiblePages(
  layout: Layout,
  scrollTop: number,
  viewportHeight: number,
  overscan: number,
): [number, number] {
  const n = layout.tops.length;
  if (n === 0) return [0, -1];
  const top = scrollTop - overscan;
  const bottom = scrollTop + viewportHeight + overscan;
  let first = pageAtOffset(layout, top);
  if (layout.tops[first] + layout.heights[first] < top) first++;
  const last = pageAtOffset(layout, bottom);
  return [Math.min(first, n - 1), Math.max(Math.min(first, n - 1), last)];
}

/** The page the reader is on: the one covering the viewport's upper third. */
export function currentPage(
  layout: Layout,
  scrollTop: number,
  viewportHeight: number,
): number {
  return pageAtOffset(layout, scrollTop + viewportHeight / 3);
}

/** Device pixels per CSS pixel for a page canvas: the display's ratio,
 * lowered so the backing store stays within `MAX_CANVAS_PIXELS`. */
export function canvasScale(
  cssWidth: number,
  cssHeight: number,
  devicePixelRatio: number,
): number {
  const area = cssWidth * cssHeight;
  if (area <= 0) return 1;
  return Math.min(
    Math.max(1, devicePixelRatio),
    Math.sqrt(MAX_CANVAS_PIXELS / area),
  );
}

/** Scroll position that keeps the point at `anchorY` (viewport-relative) on
 * the same spot of the same page after a zoom change. */
export function anchoredScroll(
  before: Layout,
  after: Layout,
  scrollTop: number,
  anchorY: number,
): number {
  if (before.tops.length === 0 || after.tops.length === 0) return 0;
  const y = scrollTop + anchorY;
  const page = pageAtOffset(before, y);
  const into = before.heights[page]
    ? (y - before.tops[page]) / before.heights[page]
    : 0;
  const target = Math.min(page, after.tops.length - 1);
  return Math.max(
    0,
    after.tops[target] + into * after.heights[target] - anchorY,
  );
}
