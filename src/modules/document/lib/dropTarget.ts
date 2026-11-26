/**
 * Lets an open document editor take paths dropped on it: from the file
 * explorer (whose drag hands paths to `App`'s path drop target) and from the
 * OS (Tauri's native drop, which the editor listens to while editing). Kept
 * tiny and dependency-free: it is part of the startup bundle.
 */
export type PathDropTarget = {
  updateTarget: (clientX: number, clientY: number) => boolean;
  dropPath: (paths: string[], clientX: number, clientY: number) => boolean;
  clearTarget: () => void;
};

export type DocumentDrop = {
  /** Whether the point is over this editor (and it is on screen). */
  accepts: (clientX: number, clientY: number) => boolean;
  hover: (active: boolean) => void;
  drop: (paths: string[], clientX: number, clientY: number) => void;
};

const drops = new Set<DocumentDrop>();

export function registerDocumentDrop(drop: DocumentDrop): () => void {
  drops.add(drop);
  return () => {
    drop.hover(false);
    drops.delete(drop);
  };
}

export function documentDropAt(x: number, y: number): DocumentDrop | null {
  for (const drop of drops) if (drop.accepts(x, y)) return drop;
  return null;
}

/** `inner` (the terminal's), with editors under the pointer served first. */
export function withDocumentDrops(inner: PathDropTarget): PathDropTarget {
  let hovered: DocumentDrop | null = null;
  const hover = (drop: DocumentDrop | null) => {
    if (hovered === drop) return;
    hovered?.hover(false);
    hovered = drop;
    drop?.hover(true);
  };
  return {
    updateTarget(x, y) {
      const drop = documentDropAt(x, y);
      hover(drop);
      if (!drop) return inner.updateTarget(x, y);
      inner.clearTarget();
      return true;
    },
    dropPath(paths, x, y) {
      const drop = documentDropAt(x, y);
      hover(null);
      if (!drop) return inner.dropPath(paths, x, y);
      drop.drop(paths, x, y);
      return true;
    },
    clearTarget() {
      hover(null);
      inner.clearTarget();
    },
  };
}
