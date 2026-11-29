// Renders the real PDF view against a synthetic PDF (makePdf.mjs), with
// `asset_pdf_stat` / `asset_pdf_read` answered from its bytes, so layout,
// zoom, text selection and range loading can be checked in any browser.
// `?pdf=large` (default: 40 pages, a landscape page 3 and a 1.4 MB picture,
// read in ranges) or `?pdf=small` (3 pages, passed whole). Every read is kept
// in `window.__pdfHarness.reads`.
import "../document-harness/harness.css";
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { createRoot } from "react-dom/client";
import PdfView from "@/modules/pdf/PdfView";
import { ThemeProvider } from "@/modules/theme";

const name = new URLSearchParams(location.search).get("pdf") ?? "large";
const bytes = new Uint8Array(
  await (await fetch(`/__pdf/${name}`)).arrayBuffer(),
);
const stat = { size: bytes.length, mtime: 1 };
const reads: { offset: number; length: number }[] = [];

mockWindows("main");
mockIPC(
  (cmd, args) => {
    const a = args as Record<string, number>;
    switch (cmd) {
      case "asset_pdf_stat":
        return { ...stat };
      case "asset_pdf_read":
        if (a.size !== stat.size || a.mtime !== stat.mtime)
          return Promise.reject("changed");
        if (a.length > 4 * 1024 * 1024 || a.offset + a.length > stat.size)
          return Promise.reject("invalid PDF range");
        reads.push({ offset: a.offset, length: a.length });
        return bytes.slice(a.offset, a.offset + a.length).buffer;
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
Object.assign(window, { __pdfHarness: { reads, size: stat.size } });

const root = document.getElementById("root");
if (root) {
  createRoot(root).render(
    <ThemeProvider>
      <div className="h-screen">
        <PdfView path={`/demo/${name}.pdf`} token="token" visible />
      </div>
    </ThemeProvider>,
  );
}
