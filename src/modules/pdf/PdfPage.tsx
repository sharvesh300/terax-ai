import type { PDFDocumentProxy } from "pdfjs-dist/legacy/build/pdf.mjs";
import { memo, useEffect, useRef } from "react";
import { canvasScale, CSS_PER_POINT, type PageSize } from "./lib/layout";

type Props = {
  doc: PDFDocumentProxy;
  index: number;
  zoom: number;
  top: number;
  width: number;
  height: number;
  /** Reports a page whose real size differs from the layout's estimate. */
  onSize: (index: number, size: PageSize) => void;
};

/** Frees a canvas's backing store now: WebKit holds it until collection
 * otherwise, and a page canvas is tens of MiB. */
function release(canvas: HTMLCanvasElement) {
  canvas.width = 0;
  canvas.height = 0;
  canvas.remove();
}

/**
 * One page: a canvas and a transparent text layer for selection. A zoom
 * change draws into a new canvas while the old one stays up (stretched), so
 * the page never flashes blank. Unmounting cancels the render and frees both.
 */
export const PdfPage = memo(function PdfPage({
  doc,
  index,
  zoom,
  top,
  width,
  height,
  onSize,
}: Props) {
  const hostRef = useRef<HTMLDivElement>(null);
  const onSizeRef = useRef(onSize);
  useEffect(() => {
    onSizeRef.current = onSize;
  }, [onSize]);

  useEffect(() => {
    const host = hostRef.current;
    if (!host) return;
    let alive = true;
    let cancel = () => {};
    let fresh: HTMLCanvasElement | null = null;
    let textLayer: { cancel: () => void } | null = null;

    void (async () => {
      const page = await doc.getPage(index + 1);
      if (!alive) return;
      const base = page.getViewport({ scale: 1 });
      onSizeRef.current(index, { width: base.width, height: base.height });
      const viewport = page.getViewport({ scale: zoom * CSS_PER_POINT });
      const out = canvasScale(
        viewport.width,
        viewport.height,
        window.devicePixelRatio || 1,
      );
      const canvas = document.createElement("canvas");
      fresh = canvas;
      canvas.width = Math.max(1, Math.floor(viewport.width * out));
      canvas.height = Math.max(1, Math.floor(viewport.height * out));
      canvas.className = "terax-pdf-canvas";
      const task = page.render({
        canvas,
        viewport,
        transform: out === 1 ? undefined : [out, 0, 0, out, 0, 0],
      });
      cancel = () => task.cancel();
      try {
        await task.promise;
      } catch {
        // Cancelled (unmounted or re-zoomed) or a broken page; the next
        // render or the placeholder takes over.
        if (fresh === canvas) {
          release(canvas);
          fresh = null;
        }
        return;
      }
      if (!alive) return;
      for (const old of host.querySelectorAll("canvas")) release(old);
      host.prepend(canvas);
      fresh = null;

      host.querySelector(".textLayer")?.remove();
      const div = document.createElement("div");
      div.className = "textLayer";
      host.append(div);
      const { TextLayer } = await import("pdfjs-dist/legacy/build/pdf.mjs");
      if (!alive) return;
      const layer = new TextLayer({
        textContentSource: page.streamTextContent({
          includeMarkedContent: true,
          disableNormalization: true,
        }),
        container: div,
        viewport,
      });
      textLayer = layer;
      await layer.render().catch(() => {});
    })().catch(() => {});

    return () => {
      alive = false;
      cancel();
      textLayer?.cancel();
      if (fresh) release(fresh);
    };
  }, [doc, index, zoom]);

  // Freed with the page, not with each zoom: the old canvas stays visible
  // until the new one is drawn.
  useEffect(() => {
    const host = hostRef.current;
    return () => {
      if (!host) return;
      for (const canvas of host.querySelectorAll("canvas")) release(canvas);
      void doc
        .getPage(index + 1)
        .then((page) => page.cleanup())
        .catch(() => {});
    };
  }, [doc, index]);

  return (
    <div
      ref={hostRef}
      className="terax-pdf-page"
      style={
        {
          top,
          width,
          height,
          "--total-scale-factor": zoom * CSS_PER_POINT,
        } as React.CSSProperties
      }
      data-page={index + 1}
    />
  );
});
