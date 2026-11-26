import { useVirtualizer } from "@tanstack/react-virtual";
import { invoke } from "@tauri-apps/api/core";
import {
  lazy,
  Suspense,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Spinner } from "@/components/ui/spinner";
import { openExternalUrl } from "@/lib/external-link";
import { IS_MAC } from "@/lib/platform";
import { useAssetGrant } from "@/lib/useAssetGrant";
import { cn } from "@/lib/utils";
import { revealInFinder } from "@/modules/explorer/lib/contextActions";
import { currentWorkspaceEnv } from "@/modules/workspace";
import type { DocumentEditorHandle } from "./editor/DocumentEditor";
import {
  linkTarget,
  type RenderCtx,
  renderBlocks,
  renderContext,
} from "./lib/dom";
import {
  chunkBlocks,
  estimateChunkHeight,
  fitZoom,
  hasImages,
  PX_PER_PT,
} from "./lib/layout";
import type { Block, DocxSaveResult, WordDocument } from "./lib/types";
import { type ReadyStatus, useWordDocument } from "./useWordDocument";

const DocumentEditor = lazy(() =>
  import("./editor/DocumentEditor").then((m) => ({
    default: m.DocumentEditor,
  })),
);

export type DocumentPaneHandle = {
  save: () => Promise<boolean>;
  undo: () => void;
  redo: () => void;
};

type Props = {
  path: string;
  visible: boolean;
  registerHandle?: (handle: DocumentPaneHandle | null) => void;
  onDirtyChange?: (dirty: boolean) => void;
};

/** Space around the page, in CSS pixels. */
const GUTTER = 24;
/** Top and bottom page margin, in points. */
const PAGE_EDGE = 54;

function formatBytes(n: number): string {
  if (n >= 1024 * 1024) return `${(n / (1024 * 1024)).toFixed(0)} MB`;
  return `${Math.ceil(n / 1024)} KB`;
}

function Message({
  title,
  detail,
  path,
}: {
  title: string;
  detail: string;
  path: string;
}) {
  return (
    <div className="flex h-full items-center justify-center p-6">
      <div className="max-w-sm text-center">
        <p className="text-sm font-medium text-foreground">{title}</p>
        <p className="mt-1 text-xs text-muted-foreground">{detail}</p>
        <Button
          variant="outline"
          size="sm"
          className="mt-4"
          onClick={() => void revealInFinder(path)}
        >
          {IS_MAC ? "Reveal in Finder" : "Reveal in File Manager"}
        </Button>
      </div>
    </div>
  );
}

export function DocumentPane({
  path,
  visible,
  registerHandle,
  onDirtyChange,
}: Props) {
  const { status, adopt, reload } = useWordDocument(path, visible);
  switch (status.kind) {
    case "loading":
      return (
        <div className="flex h-full items-center justify-center">
          <Spinner className="size-4 text-muted-foreground" />
        </div>
      );
    case "error":
      return (
        <Message
          title="This document could not be opened"
          detail={status.message}
          path={path}
        />
      );
    case "unsupported":
      return status.reason === "legacy" ? (
        <Message
          title="Legacy or protected Word file"
          detail="This is a Word 97–2003 document or a password-protected one. Terax shows .docx documents; open it in a word processor to convert or unlock it."
          path={path}
        />
      ) : (
        <Message
          title="Not a Word document"
          detail="The file is not a valid .docx package."
          path={path}
        />
      );
    case "tooLarge":
      return (
        <Message
          title="Document too large"
          detail={`This file is ${formatBytes(status.size)}; the viewer opens documents up to ${formatBytes(status.limit)}.`}
          path={path}
        />
      );
    case "ready":
      return (
        <DocumentWorkspace
          path={path}
          status={status}
          adopt={adopt}
          reload={reload}
          registerHandle={registerHandle}
          onDirtyChange={onDirtyChange}
        />
      );
  }
}

function paperOf(doc: WordDocument): React.CSSProperties {
  return {
    width: `${doc.page.width}pt`,
    paddingLeft: `${doc.page.marginLeft}pt`,
    paddingRight: `${doc.page.marginRight}pt`,
    fontSize: `${doc.defaultSize}pt`,
  };
}

function DocumentWorkspace({
  path,
  status,
  adopt,
  reload,
  registerHandle,
  onDirtyChange,
}: {
  path: string;
  status: ReadyStatus;
  adopt: ReturnType<typeof useWordDocument>["adopt"];
  reload: () => void;
  registerHandle?: Props["registerHandle"];
  onDirtyChange?: Props["onDirtyChange"];
}) {
  const { document } = status;
  const [mode, setMode] = useState<"read" | "edit">("read");
  const [dirty, setDirty] = useState(false);
  const [saving, setSaving] = useState(false);
  // The document the editor works on; held while it has unsaved edits so a
  // change on disk does not replace them.
  const [editing, setEditing] = useState({ document, hash: status.hash });
  const editorDoc = editing.document;
  // The file on disk is not the version the editor started from.
  const stale = dirty && status.hash !== editing.hash;
  const editorRef = useRef<DocumentEditorHandle>(null);
  const statusRef = useRef(status);
  statusRef.current = status;
  const dirtyRef = useRef(dirty);
  dirtyRef.current = dirty;

  useEffect(() => {
    if (!dirtyRef.current && status.hash !== editing.hash)
      setEditing({ document: status.document, hash: status.hash });
  }, [status, editing.hash]);

  const handleDirty = useCallback(
    (value: boolean) => {
      setDirty(value);
      onDirtyChange?.(value);
    },
    [onDirtyChange],
  );

  const wantsImages = useMemo(
    () =>
      hasImages(document.blocks) ||
      (document.notes ?? []).some((n) => hasImages(n.blocks)),
    [document],
  );
  const {
    urlFor,
    error: imageError,
    retry,
  } = useAssetGrant(wantsImages ? path : null);
  const imageUrl = useMemo(() => {
    const base = urlFor(path);
    return (part: string) =>
      base ? `${base}&part=${encodeURIComponent(part)}` : undefined;
  }, [urlFor, path]);

  const save = useCallback(
    async (force = false): Promise<boolean> => {
      const editor = editorRef.current;
      const current = statusRef.current;
      if (!editor || !dirtyRef.current) return true;
      setSaving(true);
      editor.setBusy(true);
      try {
        const result = await invoke<DocxSaveResult>("docx_save", {
          path,
          workspace: currentWorkspaceEnv(),
          expected: {
            mtime: current.mtime,
            size: current.size,
            hash: current.hash,
          },
          doc: { blocks: editor.snapshot() },
          force,
        });
        const name = path.split(/[\\/]/).pop() ?? path;
        if (result.kind === "saved") {
          if (result.open.kind === "ready") {
            // The editor rebuilds from the reopened document (new offsets).
            dirtyRef.current = false;
            setEditing({
              document: result.open.document,
              hash: result.open.hash,
            });
          }
          adopt(result.open);
          return true;
        }
        if (result.overwrite) {
          toast.warning("File changed on disk", {
            id: `docx-conflict:${path}`,
            description: `${name} was touched by another program while you had unsaved changes. Overwrite to keep your version.`,
            action: { label: "Overwrite", onClick: () => void save(true) },
          });
        } else {
          toast.error("File changed on disk", {
            id: `docx-conflict:${path}`,
            description: `${name} was changed by another program, so your edits can no longer be applied to it. Reload to see the new version (your edits are discarded).`,
            action: {
              label: "Reload",
              onClick: () => {
                dirtyRef.current = false;
                handleDirty(false);
                setEditing({
                  document: statusRef.current.document,
                  hash: statusRef.current.hash,
                });
                reload();
              },
            },
          });
        }
        return false;
      } catch (e) {
        toast.error("Could not save document", { description: String(e) });
        return false;
      } finally {
        editor.setBusy(false);
        setSaving(false);
      }
    },
    [path, adopt, reload, handleDirty],
  );

  useEffect(() => {
    if (!registerHandle) return;
    registerHandle({
      save: () => save(),
      undo: () => editorRef.current?.undo(),
      redo: () => editorRef.current?.redo(),
    });
    return () => registerHandle(null);
  }, [registerHandle, save]);

  const canEdit = status.editable;
  const paper = paperOf(document);

  return (
    <div className="relative flex h-full flex-col">
      {(document.truncated || imageError || stale) && (
        <div className="flex shrink-0 items-center justify-center gap-2 border-b border-border/60 bg-card px-3 py-1.5 text-xs text-muted-foreground">
          {document.truncated && (
            <span>
              This document is long; only its first part is shown, and it cannot
              be edited here.
            </span>
          )}
          {stale && (
            <>
              <span>
                The file changed on disk. Saving keeps your version only if its
                text was not changed.
              </span>
              <button
                type="button"
                className="underline"
                onClick={() => {
                  dirtyRef.current = false;
                  handleDirty(false);
                  setEditing({ document, hash: status.hash });
                }}
              >
                Discard my edits
              </button>
            </>
          )}
          {imageError && (
            <>
              <span>Images unavailable: {imageError}</span>
              <button type="button" className="underline" onClick={retry}>
                Retry
              </button>
            </>
          )}
        </div>
      )}
      <div className="relative min-h-0 flex-1">
        {mode === "read" ? (
          <>
            <ReadView document={document} imageUrl={imageUrl} paper={paper} />
            <div className="absolute right-4 top-3 z-10">
              <button
                type="button"
                disabled={!canEdit}
                title={
                  canEdit
                    ? "Edit this document"
                    : "This document is too long to edit here"
                }
                onClick={() => setMode("edit")}
                className="rounded-md border border-border/60 bg-card px-2.5 py-1 text-xs text-foreground shadow-sm transition-colors hover:bg-accent disabled:opacity-50"
              >
                Edit
              </button>
            </div>
          </>
        ) : (
          <Suspense
            fallback={
              <div className="flex h-full items-center justify-center">
                <Spinner className="size-4 text-muted-foreground" />
              </div>
            }
          >
            <div className="flex h-full flex-col">
              <DocumentEditor
                document={editorDoc}
                imageUrl={imageUrl}
                paper={paperOf(editorDoc)}
                handleRef={editorRef}
                onDirtyChange={handleDirty}
                onSave={() => void save()}
                saving={saving}
                onDone={() => setMode("read")}
                canLeave={!dirty}
              />
            </div>
          </Suspense>
        )}
      </div>
    </div>
  );
}

/** One virtualized slice of the page, rendered as plain DOM. */
function Chunk({
  blocks,
  ctx,
  className,
  style,
}: {
  blocks: readonly Block[];
  ctx: RenderCtx;
  className: string;
  style: React.CSSProperties;
}) {
  const ref = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.replaceChildren();
    renderBlocks(el, blocks, ctx);
  }, [blocks, ctx]);
  return <div ref={ref} className={className} style={style} />;
}

function ReadView({
  document,
  imageUrl,
  paper,
}: {
  document: WordDocument;
  imageUrl: RenderCtx["imageUrl"];
  paper: React.CSSProperties;
}) {
  const scrollRef = useRef<HTMLElement>(null);
  const [available, setAvailable] = useState(0);
  useEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    const observer = new ResizeObserver(([entry]) => {
      setAvailable(entry.contentRect.width - GUTTER * 2);
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  const { page, defaultSize } = document;
  const zoom = fitZoom(page.width, available);
  const notes = document.notes ?? [];
  const chunks = useMemo(() => chunkBlocks(document.blocks), [document.blocks]);
  const slices = useMemo(
    () => chunks.map((c) => document.blocks.slice(c.start, c.end)),
    [chunks, document.blocks],
  );
  const count = chunks.length + (notes.length > 0 ? 1 : 0);
  const column = page.width - page.marginLeft - page.marginRight;
  const ctx = useMemo(
    () => renderContext(document, imageUrl),
    [document, imageUrl],
  );
  // Notes count their own lists.
  const noteCtx = useMemo(
    () => ({
      ...ctx,
      markers: renderContext(
        { ...document, blocks: notes.flatMap((n) => n.blocks) },
        imageUrl,
      ).markers,
    }),
    [ctx, document, notes, imageUrl],
  );

  const virtualizer = useVirtualizer({
    count,
    getScrollElement: () => scrollRef.current,
    estimateSize: (index) => {
      const chunk = chunks[index];
      const base = chunk
        ? estimateChunkHeight(chunk, column, defaultSize)
        : 200;
      return base * zoom;
    },
    overscan: 2,
  });

  return (
    // biome-ignore lint/a11y/useKeyWithClickEvents: only delegates clicks on links, which are keyboard-activatable anchors
    <section
      ref={scrollRef}
      // biome-ignore lint/a11y/noNoninteractiveTabindex: a scrollable region must take keyboard focus to scroll
      tabIndex={0}
      className="h-full overflow-auto bg-muted/50 outline-none"
      aria-label="Document"
      // Links are anchors: keyboard activation reaches here as a click.
      onClick={(event) => {
        const href = linkTarget(event.nativeEvent);
        if (href) {
          event.preventDefault();
          void openExternalUrl(href);
        }
      }}
    >
      <div
        className="relative w-full"
        style={{ height: virtualizer.getTotalSize() + GUTTER * 2 }}
      >
        {/* One sheet behind every chunk, so rounding between measured chunks
            never shows the backdrop through the page. */}
        <div
          aria-hidden
          className="absolute border border-black/10 bg-white"
          style={{
            top: GUTTER,
            left: `calc(50% - ${(page.width * PX_PER_PT * zoom) / 2}px)`,
            width: page.width * PX_PER_PT * zoom,
            height: virtualizer.getTotalSize(),
          }}
        />
        {virtualizer.getVirtualItems().map((item) => {
          const first = item.index === 0;
          const last = item.index === count - 1;
          const chunk = chunks[item.index];
          const sheet = cn(
            "mx-auto flex select-text flex-col text-[#1f1f1f] leading-[1.2] [overflow-wrap:anywhere]",
          );
          const style: React.CSSProperties = {
            ...paper,
            zoom,
            paddingTop: first ? `${PAGE_EDGE}pt` : undefined,
            paddingBottom: last ? `${PAGE_EDGE}pt` : undefined,
          };
          return (
            <div
              key={item.key}
              data-index={item.index}
              ref={virtualizer.measureElement}
              className="absolute left-0 w-full"
              style={{ top: GUTTER, transform: `translateY(${item.start}px)` }}
            >
              {chunk ? (
                <Chunk
                  blocks={slices[item.index]}
                  ctx={ctx}
                  className={sheet}
                  style={style}
                />
              ) : (
                <div className={sheet} style={style}>
                  <section
                    aria-label="Notes"
                    className="mt-6 border-t border-black/20 pt-3 text-[0.85em]"
                  >
                    {notes.map((note) => (
                      <Chunk
                        key={`${note.endnote ? "e" : "f"}${note.mark}`}
                        blocks={note.blocks}
                        ctx={noteCtx}
                        className="flex flex-col"
                        style={{}}
                      />
                    ))}
                  </section>
                </div>
              )}
            </div>
          );
        })}
      </div>
    </section>
  );
}
