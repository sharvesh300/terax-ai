import {
  type FormEvent,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { useFileWatch } from "@/modules/markdown/useFileWatch";
import { openPdf, type OpenedPdf, PdfPasswordError } from "./lib/engine";
import {
  anchoredScroll,
  currentPage,
  type Layout,
  layoutPages,
  PAGE_GAP,
  type PageSize,
  resolveZoom,
  stepZoom,
  visiblePages,
  type Zoom,
} from "./lib/layout";
import { PdfPage } from "./PdfPage";
import "./pdf.css";

type Props = {
  path: string;
  /** Asset grant for `path` (useAssetGrant). */
  token: string;
  /** Hidden views draw nothing and free every page canvas. */
  visible: boolean;
};

type Status =
  | { kind: "loading" }
  | { kind: "ready"; pdf: OpenedPdf }
  | { kind: "password"; incorrect: boolean }
  | { kind: "error"; message: string };

const LETTER: PageSize = { width: 612, height: 792 };

function errorMessage(error: unknown): string {
  const text = error instanceof Error ? error.message : String(error);
  if (/invalid pdf|unexpected server response/i.test(text))
    return "This file is not a valid PDF.";
  return text || "The PDF could not be opened.";
}

export default function PdfView({ path, token, visible }: Props) {
  const [status, setStatus] = useState<Status>({ kind: "loading" });
  const [password, setPassword] = useState<string | undefined>();
  const [generation, setGeneration] = useState(0);
  const reload = useCallback(() => setGeneration((g) => g + 1), []);
  useFileWatch(path, visible, reload);

  // Open (and reopen on a change on disk). The last good document stays up
  // until its replacement is ready.
  // biome-ignore lint/correctness/useExhaustiveDependencies(generation): reopen trigger
  useEffect(() => {
    let alive = true;
    openPdf(token, {
      password,
      onFailure: () => {
        if (alive) reload();
      },
    }).then(
      (pdf) => {
        if (!alive) return pdf.destroy();
        setStatus({ kind: "ready", pdf });
      },
      (error: unknown) => {
        if (!alive) return;
        if (error instanceof PdfPasswordError)
          setStatus({ kind: "password", incorrect: error.incorrect });
        else setStatus({ kind: "error", message: errorMessage(error) });
      },
    );
    return () => {
      alive = false;
    };
  }, [token, password, generation, reload]);

  // Each document is destroyed once another status replaced it on screen
  // (or on unmount), never while its pages are still drawn.
  const shown = status.kind === "ready" ? status.pdf : null;
  useEffect(() => () => shown?.destroy(), [shown]);

  if (status.kind === "password")
    return (
      <PasswordPrompt
        incorrect={status.incorrect}
        onSubmit={(value) => {
          setStatus({ kind: "loading" });
          setPassword(value);
        }}
      />
    );
  if (status.kind === "error")
    return (
      <div className="flex h-full flex-col items-center justify-center gap-2 px-6 text-center">
        <p role="alert" className="text-xs text-destructive">
          {status.message}
        </p>
        <button
          type="button"
          onClick={reload}
          className="rounded-md border border-border bg-muted/60 px-3 py-1 text-xs text-foreground hover:bg-accent"
        >
          Retry
        </button>
      </div>
    );
  if (status.kind === "loading")
    return (
      <div className="flex h-full items-center justify-center text-xs text-muted-foreground">
        Loading PDF…
      </div>
    );
  return <PdfDocumentView pdf={status.pdf} visible={visible} />;
}

function PasswordPrompt({
  incorrect,
  onSubmit,
}: {
  incorrect: boolean;
  onSubmit: (password: string) => void;
}) {
  const [value, setValue] = useState("");
  const submit = (e: FormEvent) => {
    e.preventDefault();
    onSubmit(value);
  };
  return (
    <form
      onSubmit={submit}
      className="flex h-full flex-col items-center justify-center gap-2 px-6"
    >
      <label htmlFor="pdf-password" className="text-sm text-foreground">
        This PDF is password protected
      </label>
      <input
        id="pdf-password"
        type="password"
        ref={(el) => el?.focus()}
        value={value}
        onChange={(e) => setValue(e.target.value)}
        className="w-64 rounded-md border border-border bg-background px-2 py-1 text-sm outline-none focus:border-ring"
        aria-invalid={incorrect}
      />
      {incorrect && (
        <p role="alert" className="text-xs text-destructive">
          Incorrect password
        </p>
      )}
      <button
        type="submit"
        className="rounded-md border border-border bg-muted/60 px-3 py-1 text-xs text-foreground hover:bg-accent"
      >
        Open
      </button>
    </form>
  );
}

function PdfDocumentView({
  pdf,
  visible,
}: {
  pdf: OpenedPdf;
  visible: boolean;
}) {
  const { doc } = pdf;
  const scrollRef = useRef<HTMLElement>(null);
  const [viewport, setViewport] = useState({ width: 0, height: 0 });
  const [scrollTop, setScrollTop] = useState(0);
  const [zoomMode, setZoomMode] = useState<Zoom>({ kind: "fit" });
  // Every page starts at page 1's size (or Letter); real sizes arrive as
  // pages are drawn. Reading all page sizes up front would parse every page.
  // A reloaded file replaces `doc` in place (scroll and zoom stay).
  const [sized, setSized] = useState(() => ({
    doc,
    sizes: Array<PageSize>(doc.numPages).fill(LETTER),
  }));
  if (sized.doc !== doc)
    setSized({ doc, sizes: Array<PageSize>(doc.numPages).fill(LETTER) });
  const sizes = sized.sizes;
  useEffect(() => {
    let alive = true;
    void doc
      .getPage(1)
      .then((page) => {
        if (!alive) return;
        const { width, height } = page.getViewport({ scale: 1 });
        setSized((prev) =>
          prev.doc !== doc
            ? prev
            : {
                doc,
                sizes: prev.sizes.map((s) =>
                  s === LETTER ? { width, height } : s,
                ),
              },
        );
      })
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, [doc]);

  const onSize = useCallback(
    (index: number, size: PageSize) => {
      setSized((prev) => {
        const old = prev.sizes[index];
        if (
          prev.doc !== doc ||
          (old &&
            Math.abs(old.width - size.width) < 0.5 &&
            Math.abs(old.height - size.height) < 0.5)
        )
          return prev;
        const next = prev.sizes.slice();
        next[index] = size;
        return { doc, sizes: next };
      });
    },
    [doc],
  );

  const zoom = resolveZoom(zoomMode, sizes, viewport.width);
  const layout = useMemo(() => layoutPages(sizes, zoom), [sizes, zoom]);

  // Viewport size, and scroll position at most once a frame.
  useEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    const ro = new ResizeObserver(() =>
      setViewport({ width: el.clientWidth, height: el.clientHeight }),
    );
    ro.observe(el);
    let frame = 0;
    const onScroll = () => {
      if (frame) return;
      frame = requestAnimationFrame(() => {
        frame = 0;
        setScrollTop(el.scrollTop);
      });
    };
    el.addEventListener("scroll", onScroll, { passive: true });
    return () => {
      ro.disconnect();
      el.removeEventListener("scroll", onScroll);
      cancelAnimationFrame(frame);
    };
  }, []);

  // A zoom keeps the point under the anchor (pointer or viewport top) fixed.
  const prevLayout = useRef<Layout | null>(null);
  const zoomAnchor = useRef<number | null>(null);
  const prevZoom = useRef(zoom);
  useLayoutEffect(() => {
    const el = scrollRef.current;
    const before = prevLayout.current;
    prevLayout.current = layout;
    if (!el || !before || prevZoom.current === zoom) return;
    prevZoom.current = zoom;
    const anchor = zoomAnchor.current ?? 0;
    zoomAnchor.current = null;
    el.scrollTop = anchoredScroll(before, layout, el.scrollTop, anchor);
    setScrollTop(el.scrollTop);
  }, [layout, zoom]);

  const zoomTo = useCallback((next: Zoom, anchorY?: number) => {
    zoomAnchor.current = anchorY ?? null;
    setZoomMode(next);
  }, []);

  // Pinch (ctrl + wheel on a trackpad) and Cmd/Ctrl + wheel zoom.
  const zoomRef = useRef(zoom);
  useEffect(() => {
    zoomRef.current = zoom;
  }, [zoom]);
  useEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    const onWheel = (e: WheelEvent) => {
      if (!e.ctrlKey && !e.metaKey) return;
      e.preventDefault();
      const factor = Math.exp(-e.deltaY * 0.01);
      const rect = el.getBoundingClientRect();
      zoomTo(
        { kind: "scale", value: zoomRef.current * factor },
        e.clientY - rect.top,
      );
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    return () => el.removeEventListener("wheel", onWheel);
  }, [zoomTo]);

  const [first, last] = visible
    ? visiblePages(layout, scrollTop, viewport.height, viewport.height)
    : [0, -1];
  const page = currentPage(layout, scrollTop, viewport.height);

  // Pages left the screen or the tab was hidden: drop parsed page data too.
  useEffect(() => {
    if (visible) return;
    const id = setTimeout(() => void doc.cleanup().catch(() => {}), 1000);
    return () => clearTimeout(id);
  }, [doc, visible]);

  const goTo = (n: number) => {
    const el = scrollRef.current;
    const i = Math.min(Math.max(1, n), doc.numPages) - 1;
    if (el) el.scrollTop = layout.tops[i] - PAGE_GAP;
  };

  const pages = [];
  for (let i = first; i <= last; i++)
    pages.push(
      <PdfPage
        key={i}
        doc={doc}
        index={i}
        zoom={zoom}
        top={layout.tops[i]}
        width={layout.widths[i]}
        height={layout.heights[i]}
        onSize={onSize}
      />,
    );

  return (
    <div className="flex h-full min-h-0 flex-col bg-muted/40">
      <Toolbar
        page={page + 1}
        pages={doc.numPages}
        zoom={zoom}
        fit={zoomMode.kind === "fit"}
        onGoTo={goTo}
        onZoom={(next) => zoomTo(next)}
      />
      <section
        ref={scrollRef}
        className="relative min-h-0 flex-1 overflow-auto"
        aria-label="PDF pages"
      >
        <div
          className="relative mx-auto"
          style={{ height: layout.totalHeight, width: layout.totalWidth }}
        >
          {pages}
        </div>
      </section>
    </div>
  );
}

function Toolbar({
  page,
  pages,
  zoom,
  fit,
  onGoTo,
  onZoom,
}: {
  page: number;
  pages: number;
  zoom: number;
  fit: boolean;
  onGoTo: (page: number) => void;
  onZoom: (zoom: Zoom) => void;
}) {
  const [draft, setDraft] = useState<string | null>(null);
  const button =
    "rounded px-1.5 py-0.5 text-xs text-muted-foreground hover:bg-accent hover:text-foreground disabled:opacity-40 disabled:hover:bg-transparent";
  return (
    <div className="flex h-8 shrink-0 items-center justify-center gap-1 border-b border-border bg-background px-2 text-xs text-muted-foreground">
      <form
        className="flex items-center gap-1"
        onSubmit={(e) => {
          e.preventDefault();
          const n = Number.parseInt(draft ?? "", 10);
          if (Number.isFinite(n)) onGoTo(n);
          setDraft(null);
        }}
      >
        <input
          aria-label="Page"
          inputMode="numeric"
          value={draft ?? String(page)}
          onFocus={(e) => e.currentTarget.select()}
          onChange={(e) => setDraft(e.target.value.replace(/\D/g, ""))}
          onBlur={() => setDraft(null)}
          className="w-10 rounded border border-border bg-background px-1 text-center text-xs text-foreground outline-none focus:border-ring"
        />
        <span>/ {pages}</span>
      </form>
      <span className="mx-2 h-4 w-px bg-border" />
      <button
        type="button"
        className={button}
        aria-label="Zoom out"
        onClick={() => onZoom({ kind: "scale", value: stepZoom(zoom, -1) })}
      >
        −
      </button>
      <span className="w-11 text-center tabular-nums">
        {Math.round(zoom * 100)}%
      </span>
      <button
        type="button"
        className={button}
        aria-label="Zoom in"
        onClick={() => onZoom({ kind: "scale", value: stepZoom(zoom, 1) })}
      >
        +
      </button>
      <button
        type="button"
        className={button}
        disabled={fit}
        onClick={() => onZoom({ kind: "fit" })}
      >
        Fit width
      </button>
      <button
        type="button"
        className={button}
        onClick={() => onZoom({ kind: "scale", value: 1 })}
      >
        100%
      </button>
    </div>
  );
}
