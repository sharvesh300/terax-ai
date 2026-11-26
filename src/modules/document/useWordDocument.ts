import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useRef, useState } from "react";
import { useFileWatch } from "@/modules/markdown/useFileWatch";
import { currentWorkspaceEnv } from "@/modules/workspace";
import type { DocxOpenResult } from "./lib/types";

export type DocumentStatus =
  | { kind: "loading" }
  | DocxOpenResult
  | { kind: "error"; message: string };

export type ReadyStatus = Extract<DocumentStatus, { kind: "ready" }>;

/**
 * Opens the Word document at `path` and keeps it current: a change on disk
 * re-reads it once the tab is visible. A reload keeps showing the last good
 * document if the new read fails midway through a save, and an unchanged file
 * (same hash, mtime and size) is not re-rendered. `adopt` takes a result the
 * caller already has (a save returns the reopened document).
 */
export function useWordDocument(path: string, visible: boolean) {
  const [status, setStatus] = useState<DocumentStatus>({ kind: "loading" });
  const readRef = useRef<() => void>(() => {});
  const requestRef = useRef(0);

  const merge = useCallback((res: DocxOpenResult) => {
    setStatus((prev) =>
      res.kind === "ready" &&
      prev.kind === "ready" &&
      prev.hash === res.hash &&
      prev.mtime === res.mtime &&
      prev.size === res.size
        ? prev
        : res,
    );
  }, []);

  useEffect(() => {
    let alive = true;
    const workspace = currentWorkspaceEnv();
    setStatus({ kind: "loading" });

    const read = () => {
      const id = ++requestRef.current;
      invoke<DocxOpenResult>("docx_open", { path, workspace })
        .then((res) => {
          if (alive && id === requestRef.current) merge(res);
        })
        .catch((e: unknown) => {
          if (!alive || id !== requestRef.current) return;
          setStatus((prev) =>
            prev.kind === "ready"
              ? prev
              : { kind: "error", message: String(e) },
          );
        });
    };
    readRef.current = read;
    read();
    return () => {
      alive = false;
      readRef.current = () => {};
    };
  }, [path, merge]);

  useFileWatch(path, visible, () => readRef.current());

  const adopt = useCallback(
    (res: DocxOpenResult) => {
      // A read already in flight holds the file from before; drop it.
      requestRef.current++;
      merge(res);
    },
    [merge],
  );
  const reload = useCallback(() => readRef.current(), []);
  return { status, adopt, reload };
}
