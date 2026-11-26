// Renders the real document view and editor against `docx_open` results the
// Rust parser produced (fixtures/*.json), so layout and editing can be tried
// in any browser. `?doc=` picks a fixture: `editable` (default: headings,
// links, a list, a table, a picture and a locked field), `styled` (the
// parser's test document: merged cells, tracked changes, notes) or `textutil`
// (written by macOS textutil). `docx_save` is answered without writing: the
// request is kept in `window.__documentHarness.saves` and the fixture is
// returned as the saved document. Regenerate fixtures by serializing
// `open_path` for a .docx (see README).
import "./harness.css";
import { emit } from "@tauri-apps/api/event";
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { createRoot } from "react-dom/client";
import { Toaster } from "sonner";
import { DocumentPane } from "@/modules/document/DocumentPane";
import { withDocumentDrops } from "@/modules/document/lib/dropTarget";
import { ThemeProvider } from "@/modules/theme";
import editable from "./fixtures/editable.json";
import styled from "./fixtures/styled.json";
import textutil from "./fixtures/textutil.json";

const fixtures: Record<string, unknown> = { editable, styled, textutil };
const name = new URLSearchParams(location.search).get("doc") ?? "editable";
const PATH = `/demo/${name}.docx`;
const log: { cmd: string; args: unknown }[] = [];
const saves: unknown[] = [];
const staged: string[] = [];
// What the file explorer's drag hands to App, minus the terminal.
const explorerDrop = withDocumentDrops({
  updateTarget: () => false,
  dropPath: () => false,
  clearTarget: () => {},
});
const state = { dirty: false };

mockWindows("main");
mockIPC(
  (cmd, args) => {
    log.push({ cmd, args });
    switch (cmd) {
      // Real IPC hands back a fresh copy every time.
      case "docx_open":
        return fixtures[name]
          ? structuredClone(fixtures[name])
          : Promise.reject(`no fixture ${name}`);
      case "docx_save":
        saves.push((args as { doc: unknown }).doc);
        return { kind: "saved", open: structuredClone(fixtures[name]) };
      // Staged pictures all show as fixtures/image1.png (240 by 120).
      case "docx_stage_image":
      case "docx_stage_image_path":
        staged.push(cmd === "docx_stage_image" ? "bytes" : String((args as { path: string }).path));
        return { id: `pic${staged.length}`, width: 240, height: 120, mime: "image/png" };
      case "docx_release_images":
        return null;
      case "asset_grant":
        return "token";
      case "fs_canonicalize":
        return (args as { path: string }).path;
      case "plugin:store|load":
        return 1;
      case "plugin:store|get":
        return [null, false];
      case "plugin:store|entries":
      case "plugin:store|keys":
      case "plugin:store|values":
        return [];
      default:
        return null;
    }
  },
  { shouldMockEvents: true },
);
// The asset protocol is not reachable from a browser; serve parts locally.
Object.assign(
  (window as unknown as { __TAURI_INTERNALS__: object }).__TAURI_INTERNALS__,
  {
    convertFileSrc: (file: string) => `/__media/${encodeURIComponent(file)}`,
  },
);
const handle: { current: { save: () => Promise<boolean> } | null } = {
  current: null,
};
Object.assign(window, {
  __documentHarness: {
    path: PATH,
    log,
    saves,
    staged,
    state,
    handle,
    explorerDrop,
    /** Simulates Tauri's native OS file drop at client coordinates. */
    osDrop: (paths: string[], x: number, y: number) =>
      emit("tauri://drag-drop", { paths, position: { x, y } }),
  },
});

const root = document.getElementById("root");
if (root) {
  createRoot(root).render(
    <ThemeProvider>
      <div className="h-screen">
        <DocumentPane
          path={PATH}
          visible
          registerHandle={(h) => {
            handle.current = h;
          }}
          onDirtyChange={(dirty) => {
            state.dirty = dirty;
          }}
        />
      </div>
      <Toaster />
    </ThemeProvider>,
  );
}
