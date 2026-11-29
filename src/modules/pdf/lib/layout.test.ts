import { describe, expect, it } from "vitest";
import {
  anchoredScroll,
  canvasScale,
  CSS_PER_POINT,
  currentPage,
  fitWidthZoom,
  layoutPages,
  MAX_CANVAS_PIXELS,
  MAX_ZOOM,
  MIN_ZOOM,
  PAGE_GAP,
  stepZoom,
  visiblePages,
} from "./layout";

const letter = { width: 612, height: 792 };
const wide = { width: 792, height: 612 };

describe("layoutPages", () => {
  it("stacks pages with gaps and centres on the widest", () => {
    const l = layoutPages([letter, wide, letter], 1);
    const h = Math.round(792 * CSS_PER_POINT);
    expect(l.tops).toEqual([
      PAGE_GAP,
      PAGE_GAP * 2 + h,
      PAGE_GAP * 3 + h + Math.round(612 * CSS_PER_POINT),
    ]);
    expect(l.totalWidth).toBe(Math.round(792 * CSS_PER_POINT) + 2 * PAGE_GAP);
    expect(l.totalHeight).toBe(l.tops[2] + h + PAGE_GAP);
  });

  it("is empty for a document without pages", () => {
    const l = layoutPages([], 1);
    expect(l.totalHeight).toBe(0);
    expect(visiblePages(l, 0, 500, 100)).toEqual([0, -1]);
  });
});

describe("visiblePages", () => {
  const l = layoutPages(Array(100).fill(letter), 1);
  const page = l.heights[0] + PAGE_GAP;

  it("returns only the pages on screen plus the overscan", () => {
    expect(visiblePages(l, 0, 500, 0)).toEqual([0, 0]);
    expect(visiblePages(l, page * 10 + 5, 500, 0)).toEqual([10, 10]);
    expect(visiblePages(l, page * 10 + 5, 500, page)).toEqual([9, 11]);
  });

  it("skips a page that ends above the viewport", () => {
    // Scrolled into the gap below page 3: page 3 is not shown.
    const y = l.tops[3] + l.heights[3] + 2;
    expect(visiblePages(l, y, 100, 0)[0]).toBe(4);
  });

  it("stays in bounds past the end", () => {
    expect(visiblePages(l, l.totalHeight + 1000, 500, 0)).toEqual([99, 99]);
  });
});

describe("zoom", () => {
  it("fits the widest page to the container", () => {
    const z = fitWidthZoom([letter, wide], 800 + 2 * PAGE_GAP);
    expect(z * 792 * CSS_PER_POINT).toBeCloseTo(800);
  });

  it("clamps fit and steps to the supported range", () => {
    expect(fitWidthZoom([letter], 10)).toBe(MIN_ZOOM);
    expect(fitWidthZoom([{ width: 1, height: 1 }], 10000)).toBe(MAX_ZOOM);
    expect(fitWidthZoom([], 800)).toBe(1);
    expect(stepZoom(1, 1)).toBe(1.1);
    expect(stepZoom(1, -1)).toBe(0.9);
    expect(stepZoom(1.05, -1)).toBe(1);
    expect(stepZoom(MAX_ZOOM, 1)).toBe(MAX_ZOOM);
    expect(stepZoom(MIN_ZOOM, -1)).toBe(MIN_ZOOM);
  });

  it("keeps the anchored point on the same page spot", () => {
    const sizes = Array(20).fill(letter);
    const before = layoutPages(sizes, 1);
    const after = layoutPages(sizes, 2);
    const top = before.tops[5] + before.heights[5] / 2 - 100;
    const next = anchoredScroll(before, after, top, 100);
    expect(next + 100).toBeCloseTo(after.tops[5] + after.heights[5] / 2, 0);
  });
});

describe("canvasScale", () => {
  it("uses the display ratio for ordinary pages", () => {
    expect(canvasScale(800, 1000, 2)).toBe(2);
    expect(canvasScale(800, 1000, 0.5)).toBe(1);
  });

  it("caps the backing store of a large page", () => {
    const s = canvasScale(4000, 5000, 2);
    expect(4000 * s * 5000 * s).toBeLessThanOrEqual(MAX_CANVAS_PIXELS + 1);
  });
});

describe("currentPage", () => {
  it("reports the page under the upper third of the viewport", () => {
    const l = layoutPages(Array(10).fill(letter), 1);
    expect(currentPage(l, 0, 900)).toBe(0);
    expect(currentPage(l, l.tops[4], 900)).toBe(4);
  });
});
