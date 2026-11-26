import { baseKeymap, chainCommands } from "prosemirror-commands";
import { history, redo, undo } from "prosemirror-history";
import { keymap } from "prosemirror-keymap";
import type { Node as PMNode } from "prosemirror-model";
import { type Command, EditorState, TextSelection } from "prosemirror-state";
import { EditorView } from "prosemirror-view";
import {
  type ReactNode,
  useCallback,
  useEffect,
  useImperativeHandle,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { ImageAdd01Icon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { toast } from "sonner";
import { openExternalUrl } from "@/lib/external-link";
import { nativeDropClientPoint } from "@/lib/nativeDropPoint";
import { IS_MAC, IS_WINDOWS } from "@/lib/platform";
import { cn } from "@/lib/utils";
import { type RenderCtx, renderContext } from "../lib/dom";
import { fontStack } from "../lib/layout";
import { styleOf } from "../lib/resolve";
import { registerDocumentDrop } from "../lib/dropTarget";
import type { Align, SaveBlock, StagedImage, WordDocument } from "../lib/types";
import {
  currentAlign,
  enter,
  indentList,
  insertBreak,
  insertTab,
  listActive,
  listMarkers,
  type ListKind,
  setAlign,
  setStyle,
  type Toggle,
  toggle,
  toggleActive,
  toggleList,
  unlistAtStart,
  vert,
  vertActive,
  currentFontSize,
  FONT_SIZES,
  insertPictures,
  pictureSize,
  setFontSize,
  stepFontSize,
} from "./commands";
import { fromEditorDoc, toEditorDoc } from "./convert";
import {
  isPicturePath,
  PICTURE_ACCEPT,
  PICTURE_HINT,
  pastedPictures,
  releaseStaged,
  stageBlob,
  stagedUrl,
  stagePath,
} from "./pictures";
import { createSchema, type LockedTable } from "./schema";

export type DocumentEditorHandle = {
  /** The edited document as `docx_save` takes it. */
  snapshot: () => SaveBlock[];
  undo: () => void;
  redo: () => void;
  focus: () => void;
  /** Ignore input while a save is in flight. */
  setBusy: (busy: boolean) => void;
};

type Props = {
  document: WordDocument;
  imageUrl: RenderCtx["imageUrl"];
  /** Paper styling shared with the reader. */
  paper: React.CSSProperties;
  handleRef: React.Ref<DocumentEditorHandle>;
  onDirtyChange: (dirty: boolean) => void;
  onSave: () => void;
  saving: boolean;
  /** Back to the reader; only offered without unsaved edits. */
  onDone: () => void;
  canLeave: boolean;
};

type Built = {
  ctx: RenderCtx;
  state: EditorState;
};

function build(doc: WordDocument, imageUrl: RenderCtx["imageUrl"]): Built {
  const ctx = renderContext(doc, imageUrl);
  const locked: LockedTable = new Map();
  const schema = createSchema(ctx, locked, stagedUrl);
  const content = toEditorDoc(schema, doc, locked);
  const { tables } = ctx;
  const state = EditorState.create({
    doc: content,
    plugins: [
      history(),
      keymap({
        Enter: enter(tables),
        "Shift-Enter": insertBreak,
        Backspace: unlistAtStart,
        Tab: chainCommands(indentList(1), insertTab),
        "Shift-Tab": indentList(-1),
        "Mod-b": toggle(tables, "bold"),
        "Mod-i": toggle(tables, "italic"),
        "Mod-u": toggle(tables, "underline"),
        "Mod-Shift-x": toggle(tables, "strike"),
        "Mod-.": vert("super"),
        "Mod-,": vert("sub"),
        "Mod->": stepFontSize(tables, 1, doc.defaultSize),
        "Mod-<": stepFontSize(tables, -1, doc.defaultSize),
        "Mod-z": undo,
        "Shift-Mod-z": redo,
        "Mod-y": redo,
      }),
      keymap(baseKeymap),
      listMarkers(tables),
    ],
  });
  return { ctx, state };
}

function ToolButton({
  label,
  active,
  disabled,
  onRun,
  children,
  hint,
}: {
  label: string;
  active?: boolean;
  disabled?: boolean;
  onRun: () => void;
  children: ReactNode;
  hint?: string;
}) {
  return (
    <button
      type="button"
      aria-label={label}
      aria-pressed={active}
      title={hint ?? label}
      disabled={disabled}
      // Keep the editor's selection: act on mousedown, never take focus.
      onMouseDown={(e) => {
        e.preventDefault();
        if (!disabled) onRun();
      }}
      className={cn(
        "inline-flex h-6 min-w-6 items-center justify-center rounded px-1.5 text-xs transition-colors",
        active
          ? "bg-accent text-foreground"
          : "text-muted-foreground hover:bg-accent/60 hover:text-foreground",
        disabled && "pointer-events-none opacity-40",
      )}
    >
      {children}
    </button>
  );
}

function Divider() {
  return <span aria-hidden className="mx-1 h-4 w-px bg-border" />;
}

const ALIGNS: { value: Align; label: string }[] = [
  { value: "left", label: "Align left" },
  { value: "center", label: "Center" },
  { value: "right", label: "Align right" },
  { value: "justify", label: "Justify" },
];

export function DocumentEditor({
  document,
  imageUrl,
  paper,
  handleRef,
  onDirtyChange,
  onSave,
  saving,
  onDone,
  canLeave,
}: Props) {
  const mountRef = useRef<HTMLDivElement>(null);
  const viewRef = useRef<EditorView | null>(null);
  const savedRef = useRef<PMNode | null>(null);
  const busyRef = useRef(false);
  const dirtyRef = useRef(false);
  const onDirtyRef = useRef(onDirtyChange);
  onDirtyRef.current = onDirtyChange;
  const [, setTick] = useState(0);
  const [error, setError] = useState<string | null>(null);
  const tablesRef = useRef<RenderCtx["tables"] | null>(null);
  // Read through refs so a late image grant or new links never rebuild
  // the editor (which would drop its state).
  const imageRef = useRef(imageUrl);
  imageRef.current = imageUrl;
  const linksRef = useRef(document.links);
  linksRef.current = document.links;
  const docRef = useRef(document);
  docRef.current = document;
  const rootRef = useRef<HTMLDivElement>(null);
  const fileInputRef = useRef<HTMLInputElement>(null);
  // Pictures staged by this editor, released when it closes.
  const stagedRef = useRef(new Set<string>());
  const [dropActive, setDropActive] = useState(false);

  const insertStaged = useCallback((infos: StagedImage[], pos?: number) => {
    const v = viewRef.current;
    if (!v || !infos.length) return;
    for (const info of infos) stagedRef.current.add(info.id);
    // Fit the paragraph the picture lands in (a table cell is narrower than
    // the page), as Word does.
    const { page } = docRef.current;
    let column = page.width - page.marginLeft - page.marginRight;
    try {
      const at = Math.min(
        pos ?? v.state.selection.from,
        v.state.doc.content.size,
      );
      const { node } = v.domAtPos(at);
      const block = (
        node instanceof Element ? node : node.parentElement
      )?.closest("p,h1,h2,h3,h4,h5,h6");
      if (block) {
        const css = getComputedStyle(block);
        const inner =
          block.clientWidth -
          Number.parseFloat(css.paddingLeft) -
          Number.parseFloat(css.paddingRight);
        if (inner > 0) column = Math.min(column, inner * 0.75);
      }
    } catch {
      // Unmapped position: keep the page column.
    }
    const pictures = infos.map((info) => ({
      staged: info.id,
      ...pictureSize(info.width, info.height, column),
    }));
    if (!insertPictures(pictures, pos)(v.state, v.dispatch))
      insertPictures(pictures)(v.state, v.dispatch);
    v.focus();
  }, []);

  /** Stages every picture, reporting the ones that fail, and inserts the rest. */
  const intake = useCallback(
    async (work: Promise<StagedImage>[], pos?: number) => {
      const results = await Promise.allSettled(work);
      const staged: StagedImage[] = [];
      for (const result of results) {
        if (result.status === "fulfilled") staged.push(result.value);
        else
          toast.error("Could not add the picture", {
            description: String(result.reason),
          });
      }
      insertStaged(staged, pos);
    },
    [insertStaged],
  );
  const addBlobs = useCallback(
    (blobs: Blob[], pos?: number) => intake(blobs.map(stageBlob), pos),
    [intake],
  );
  const addPaths = useCallback(
    (paths: string[], x?: number, y?: number) => {
      const pictures = paths.filter(isPicturePath);
      if (!pictures.length) {
        toast.error(PICTURE_HINT);
        return Promise.resolve();
      }
      const v = viewRef.current;
      const pos =
        v && x !== undefined && y !== undefined
          ? v.posAtCoords({ left: x, top: y })?.pos
          : undefined;
      return intake(pictures.map(stagePath), pos);
    },
    [intake],
  );
  const intakeRef = useRef({ addBlobs, addPaths });
  intakeRef.current = { addBlobs, addPaths };

  // Files dropped from the explorer (through App's path drop target) or the
  // OS (Tauri's native drop) onto this editor become pictures.
  useEffect(() => {
    const accepts = (x: number, y: number) => {
      const root = rootRef.current;
      if (!root || busyRef.current) return false;
      const hit = window.document.elementFromPoint(x, y);
      return !!hit && root.contains(hit);
    };
    const unregister = registerDocumentDrop({
      accepts,
      hover: setDropActive,
      drop: (paths, x, y) => void intakeRef.current.addPaths(paths, x, y),
    });
    let disposed = false;
    let unlisten: (() => void) | null = null;
    void getCurrentWebview()
      .onDragDropEvent((e) => {
        const p = e.payload;
        if (p.type === "leave") {
          setDropActive(false);
          return;
        }
        const { x, y } = nativeDropClientPoint(
          p.position,
          IS_WINDOWS,
          window.devicePixelRatio,
        );
        if (p.type === "enter" || p.type === "over") {
          setDropActive(accepts(x, y));
          return;
        }
        setDropActive(false);
        if (p.paths.length && accepts(x, y))
          void intakeRef.current.addPaths(p.paths, x, y);
      })
      .then((fn) => {
        if (disposed) fn();
        else unlisten = fn;
      })
      .catch(() => {});
    const staged = stagedRef.current;
    return () => {
      disposed = true;
      unregister();
      unlisten?.();
      releaseStaged([...staged]);
    };
  }, []);

  const reportDirty = useCallback((doc: PMNode) => {
    const dirty = savedRef.current !== null && !doc.eq(savedRef.current);
    if (dirty !== dirtyRef.current) {
      dirtyRef.current = dirty;
      onDirtyRef.current(dirty);
    }
  }, []);

  // Build or rebuild the editor when the document (re)loads. After a save
  // the model carries new offsets, so history starts over; the selection is
  // kept by position (the content is the same).
  useLayoutEffect(() => {
    const mount = mountRef.current;
    if (!mount) return;
    let built: Built;
    try {
      built = build(document, (part) => imageRef.current(part));
    } catch (e) {
      setError(String(e instanceof Error ? e.message : e));
      return;
    }
    setError(null);
    tablesRef.current = built.ctx.tables;
    let state = built.state;
    const previous = viewRef.current;
    if (previous) {
      const { from, to } = previous.state.selection;
      const max = state.doc.content.size;
      try {
        state = state.apply(
          state.tr.setSelection(
            TextSelection.create(
              state.doc,
              Math.min(from, max),
              Math.min(to, max),
            ),
          ),
        );
      } catch {
        // Positions outside a text block: keep the default selection.
      }
      previous.updateState(state);
      savedRef.current = state.doc;
      reportDirty(state.doc);
      setTick((t) => t + 1);
      return;
    }
    const view = new EditorView(mount, {
      state,
      editable: () => !busyRef.current,
      attributes: {
        class: "terax-doc-editor flex flex-col outline-none",
        spellcheck: "true",
        "aria-label": "Document",
        role: "textbox",
        "aria-multiline": "true",
      },
      handlePaste: (_view, event) => {
        const files = pastedPictures(event.clipboardData);
        if (!files.length) return false;
        event.preventDefault();
        void intakeRef.current.addBlobs(files);
        return true;
      },
      handleDrop: (v, event, _slice, moved) => {
        if (moved) return false;
        const files = [...(event.dataTransfer?.files ?? [])].filter((f) =>
          f.type.startsWith("image/"),
        );
        if (!files.length) return false;
        event.preventDefault();
        const pos = v.posAtCoords({
          left: event.clientX,
          top: event.clientY,
        })?.pos;
        void intakeRef.current.addBlobs(files, pos);
        return true;
      },
      handleClickOn: (_view, _pos, _node, _nodePos, event) => {
        const anchor = (event.target as Element).closest?.("a[data-link]");
        if (anchor && (event.metaKey || event.ctrlKey)) {
          const id = Number((anchor as HTMLElement).dataset.link);
          const href = linksRef.current?.find((l) => l.id === id)?.href;
          if (href) void openExternalUrl(href);
          return true;
        }
        return false;
      },
      dispatchTransaction(tr) {
        const v = viewRef.current;
        if (!v) return;
        v.updateState(v.state.apply(tr));
        if (tr.docChanged) reportDirty(v.state.doc);
        setTick((t) => t + 1);
      },
    });
    viewRef.current = view;
    savedRef.current = state.doc;
    setTick((t) => t + 1);
    // The document object changes on every load; rebuilds key off it.
  }, [document, reportDirty]);

  useEffect(
    () => () => {
      viewRef.current?.destroy();
      viewRef.current = null;
    },
    [],
  );

  useImperativeHandle(
    handleRef,
    () => ({
      snapshot: () =>
        viewRef.current ? fromEditorDoc(viewRef.current.state.doc) : [],
      undo: () => {
        const v = viewRef.current;
        if (v) undo(v.state, v.dispatch);
      },
      redo: () => {
        const v = viewRef.current;
        if (v) redo(v.state, v.dispatch);
      },
      focus: () => viewRef.current?.focus(),
      setBusy: (busy) => {
        busyRef.current = busy;
        viewRef.current?.setProps({});
      },
    }),
    [],
  );

  const view = viewRef.current;
  const tables = tablesRef.current;
  const run = (command: Command) => {
    if (view) command(view.state, view.dispatch);
  };
  const can = (command: Command) => !!view && command(view.state);

  const styleOptions = useMemo(
    () =>
      [...document.styles]
        .filter((s) => s.id)
        .sort(
          (a, b) =>
            (a.heading ?? 0) - (b.heading ?? 0) || a.name.localeCompare(b.name),
        ),
    [document.styles],
  );

  if (error) {
    return (
      <div className="flex h-full items-center justify-center p-6 text-center text-sm text-muted-foreground">
        {error}
      </div>
    );
  }

  const state = view?.state;
  const para = state?.selection.$from.parent;
  const currentStyle = para?.type.name === "paragraph" ? para.attrs.style : "";
  const toggleButton = (
    name: Toggle,
    label: string,
    glyph: ReactNode,
    keys: string,
  ) => (
    <ToolButton
      label={label}
      hint={`${label} (${keys})`}
      active={!!state && !!tables && toggleActive(state, tables, name)}
      disabled={!tables || !can(toggle(tables, name))}
      onRun={() => tables && run(toggle(tables, name))}
    >
      {glyph}
    </ToolButton>
  );
  const listButton = (kind: ListKind, label: string, glyph: string) => (
    <ToolButton
      label={label}
      hint={
        tables && !can(toggleList(tables, kind))
          ? `${label}: this document defines no such list yet`
          : label
      }
      active={!!state && !!tables && listActive(state, tables, kind)}
      disabled={!tables || !can(toggleList(tables, kind))}
      onRun={() => tables && run(toggleList(tables, kind))}
    >
      {glyph}
    </ToolButton>
  );
  const align = state && tables ? currentAlign(state, tables) : "left";
  const fallbackSize = document.defaultSize;
  const fontSize =
    state && tables ? currentFontSize(state, tables, fallbackSize) : null;

  return (
    <div className="flex h-full flex-col">
      <div
        role="toolbar"
        aria-label="Formatting"
        className="flex shrink-0 flex-wrap items-center gap-0.5 border-b border-border/60 bg-card px-2 py-1"
      >
        <select
          aria-label="Paragraph style"
          className="h-6 max-w-40 rounded border border-border/60 bg-background px-1 text-xs"
          value={currentStyle}
          disabled={!tables || !can(setStyle(tables, currentStyle))}
          onChange={(e) => {
            if (tables) run(setStyle(tables, e.target.value));
            view?.focus();
          }}
        >
          {currentStyle && !styleOptions.some((s) => s.id === currentStyle) && (
            <option value={currentStyle}>
              {tables ? styleOf(tables, currentStyle).name : currentStyle}
            </option>
          )}
          {styleOptions.map((s) => (
            <option key={s.id} value={s.id}>
              {s.name.replace(/^heading/i, "Heading")}
            </option>
          ))}
        </select>
        <FontSizeField
          value={fontSize}
          disabled={!tables || !can(setFontSize(tables, 12, fallbackSize))}
          onCommit={(pt) => {
            if (tables) run(setFontSize(tables, pt, fallbackSize));
            view?.focus();
          }}
          onCancel={() => view?.focus()}
        />
        <ToolButton
          label="Decrease font size"
          hint={`Decrease font size (${IS_MAC ? "⇧⌘<" : "Ctrl+Shift+<"})`}
          disabled={!tables || !can(stepFontSize(tables, -1, fallbackSize))}
          onRun={() => tables && run(stepFontSize(tables, -1, fallbackSize))}
        >
          <span className="text-[10px]">A</span>−
        </ToolButton>
        <ToolButton
          label="Increase font size"
          hint={`Increase font size (${IS_MAC ? "⇧⌘>" : "Ctrl+Shift+>"})`}
          disabled={!tables || !can(stepFontSize(tables, 1, fallbackSize))}
          onRun={() => tables && run(stepFontSize(tables, 1, fallbackSize))}
        >
          A+
        </ToolButton>
        <Divider />
        {toggleButton("bold", "Bold", <b>B</b>, "⌘B")}
        {toggleButton(
          "italic",
          "Italic",
          <i className="font-serif">I</i>,
          "⌘I",
        )}
        {toggleButton("underline", "Underline", <u>U</u>, "⌘U")}
        {toggleButton("strike", "Strikethrough", <s>S</s>, "⇧⌘X")}
        <ToolButton
          label="Superscript"
          active={!!state && vertActive(state, "super")}
          onRun={() => run(vert("super"))}
        >
          x<sup>2</sup>
        </ToolButton>
        <ToolButton
          label="Subscript"
          active={!!state && vertActive(state, "sub")}
          onRun={() => run(vert("sub"))}
        >
          x<sub>2</sub>
        </ToolButton>
        <Divider />
        {ALIGNS.map((a) => (
          <ToolButton
            key={a.value}
            label={a.label}
            active={align === a.value}
            disabled={!tables}
            onRun={() => tables && run(setAlign(tables, a.value))}
          >
            <AlignGlyph align={a.value} />
          </ToolButton>
        ))}
        <Divider />
        {listButton("bullet", "Bulleted list", "•≡")}
        {listButton("number", "Numbered list", "1≡")}
        <ToolButton
          label="Decrease list level"
          hint="Decrease list level (⇧Tab)"
          disabled={!can(indentList(-1))}
          onRun={() => run(indentList(-1))}
        >
          ⇤
        </ToolButton>
        <ToolButton
          label="Increase list level"
          hint="Increase list level (Tab)"
          disabled={!can(indentList(1))}
          onRun={() => run(indentList(1))}
        >
          ⇥
        </ToolButton>
        <Divider />
        <ToolButton
          label="Insert picture"
          hint="Insert picture (or paste one, or drop a file on the page)"
          disabled={!view}
          onRun={() => fileInputRef.current?.click()}
        >
          <HugeiconsIcon icon={ImageAdd01Icon} size={14} />
        </ToolButton>
        <input
          ref={fileInputRef}
          type="file"
          accept={PICTURE_ACCEPT}
          multiple
          hidden
          onChange={(e) => {
            const files = [...(e.target.files ?? [])];
            e.target.value = "";
            if (files.length) void addBlobs(files);
          }}
        />
        <Divider />
        <ToolButton
          label="Undo"
          hint="Undo (⌘Z)"
          disabled={!can(undo)}
          onRun={() => run(undo)}
        >
          ↶
        </ToolButton>
        <ToolButton
          label="Redo"
          hint="Redo (⇧⌘Z)"
          disabled={!can(redo)}
          onRun={() => run(redo)}
        >
          ↷
        </ToolButton>
        <div className="ml-auto flex items-center gap-1.5 pl-2">
          <span
            className="text-[11px] text-muted-foreground"
            aria-live="polite"
          >
            {saving ? "Saving…" : dirtyRef.current ? "Unsaved changes" : ""}
          </span>
          <button
            type="button"
            className="h-6 rounded bg-primary px-2 text-xs text-primary-foreground disabled:opacity-40"
            disabled={!dirtyRef.current || saving}
            title={IS_MAC ? "Save (⌘S)" : "Save (Ctrl+S)"}
            onMouseDown={(e) => e.preventDefault()}
            onClick={onSave}
          >
            Save
          </button>
          <button
            type="button"
            className="h-6 rounded border border-border/60 px-2 text-xs text-foreground hover:bg-accent disabled:opacity-40"
            disabled={!canLeave || saving}
            title={
              canLeave ? "Back to reading" : "Save or undo your changes first"
            }
            onClick={onDone}
          >
            Done
          </button>
        </div>
      </div>
      <div
        ref={rootRef}
        className="min-h-0 flex-1 overflow-auto bg-muted/50 py-6"
      >
        <div
          className={cn(
            "mx-auto select-text border border-black/10 bg-white text-[#1f1f1f] leading-[1.2] [overflow-wrap:anywhere]",
            dropActive && "outline-2 outline-offset-4 outline-primary/60",
          )}
          style={{
            ...paper,
            fontFamily: fontStack(undefined),
            paddingTop: "54pt",
            paddingBottom: "54pt",
          }}
        >
          <div ref={mountRef} />
        </div>
      </div>
    </div>
  );
}

function AlignGlyph({ align }: { align: Align }) {
  const justify =
    align === "center"
      ? "items-center"
      : align === "right"
        ? "items-end"
        : "items-start";
  const short = align === "justify" ? 12 : 8;
  return (
    <span aria-hidden className={cn("flex w-3 flex-col gap-[2px]", justify)}>
      <span className="block h-px w-3 bg-current" />
      <span className="block h-px bg-current" style={{ width: short }} />
      <span className="block h-px bg-current" style={{ width: short + 2 }} />
    </span>
  );
}

/** An editable size box: shows the selection's size (blank when mixed),
 * applies a typed size on Enter or when focus leaves. */
function FontSizeField({
  value,
  disabled,
  onCommit,
  onCancel,
}: {
  value: number | null;
  disabled?: boolean;
  onCommit: (pt: number) => void;
  onCancel: () => void;
}) {
  const [draft, setDraft] = useState<string | null>(null);
  const shown = draft ?? (value === null ? "" : String(value));
  const commit = () => {
    if (draft === null) return;
    const pt = Number(draft.replace(",", ".").trim());
    setDraft(null);
    // Word sizes go in half points.
    if (pt > 0 && pt <= 1638 && pt !== value) onCommit(Math.round(pt * 2) / 2);
  };
  return (
    <>
      <input
        aria-label="Font size"
        title="Font size (points)"
        list="terax-doc-font-sizes"
        inputMode="decimal"
        disabled={disabled}
        value={shown}
        placeholder={value === null ? "–" : undefined}
        onFocus={(e) => {
          setDraft(shown);
          e.currentTarget.select();
        }}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={commit}
        onKeyDown={(e) => {
          if (e.key === "Enter") {
            e.preventDefault();
            commit();
            onCancel();
          } else if (e.key === "Escape") {
            e.preventDefault();
            setDraft(null);
            onCancel();
          }
        }}
        className="ml-1 h-6 w-12 rounded border border-border/60 bg-background px-1 text-center text-xs tabular-nums disabled:opacity-40"
      />
      <datalist id="terax-doc-font-sizes">
        {FONT_SIZES.map((size) => (
          <option key={size} value={size} />
        ))}
      </datalist>
    </>
  );
}
