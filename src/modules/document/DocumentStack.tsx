import { useCallback, useEffect, useRef } from "react";
import { cn } from "@/lib/utils";
import type { DocumentTab, Tab } from "@/modules/tabs";
import { DocumentPane, type DocumentPaneHandle } from "./DocumentPane";

type Props = {
  tabs: Tab[];
  activeId: number;
  registerHandle: (id: number, handle: DocumentPaneHandle | null) => void;
  onDirtyChange: (id: number, dirty: boolean) => void;
};

export function DocumentStack({
  tabs,
  activeId,
  registerHandle,
  onDirtyChange,
}: Props) {
  const documents = tabs.filter(
    (t): t is DocumentTab => t.kind === "document" && !t.cold,
  );

  // Stable per-tab callbacks, so panes are not re-rendered by new closures.
  const handleCallbacks = useRef(
    new Map<number, (h: DocumentPaneHandle | null) => void>(),
  );
  const dirtyCallbacks = useRef(new Map<number, (dirty: boolean) => void>());
  const registerRef = useRef(registerHandle);
  const dirtyRef = useRef(onDirtyChange);
  useEffect(() => {
    registerRef.current = registerHandle;
    dirtyRef.current = onDirtyChange;
  }, [registerHandle, onDirtyChange]);

  const handleFor = useCallback((id: number) => {
    let cb = handleCallbacks.current.get(id);
    if (!cb) {
      cb = (h) => registerRef.current(id, h);
      handleCallbacks.current.set(id, cb);
    }
    return cb;
  }, []);
  const dirtyFor = useCallback((id: number) => {
    let cb = dirtyCallbacks.current.get(id);
    if (!cb) {
      cb = (dirty) => dirtyRef.current(id, dirty);
      dirtyCallbacks.current.set(id, cb);
    }
    return cb;
  }, []);

  const liveIds = documents.map((t) => t.id).join(",");
  useEffect(() => {
    const live = new Set(liveIds.split(",").filter(Boolean).map(Number));
    for (const map of [handleCallbacks.current, dirtyCallbacks.current]) {
      for (const id of map.keys()) if (!live.has(id)) map.delete(id);
    }
  }, [liveIds]);

  if (documents.length === 0) return null;
  return (
    <div className="relative h-full w-full">
      {documents.map((t) => {
        const visible = t.id === activeId;
        return (
          <div
            key={t.id}
            className={cn(
              "absolute inset-0",
              !visible && "invisible pointer-events-none",
            )}
            aria-hidden={!visible}
          >
            <DocumentPane
              path={t.path}
              visible={visible}
              registerHandle={handleFor(t.id)}
              onDirtyChange={dirtyFor(t.id)}
            />
          </div>
        );
      })}
    </div>
  );
}
