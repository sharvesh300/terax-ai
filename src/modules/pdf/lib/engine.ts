import { invoke } from "@tauri-apps/api/core";
import type {
  PDFDocumentProxy,
  PDFWorker,
} from "pdfjs-dist/legacy/build/pdf.mjs";

// The legacy build carries polyfills for the newest JS built-ins the modern
// build calls unguarded (Map#getOrInsertComputed, Math.sumPrecise), which
// older macOS WebKit and WebKitGTK lack.
type Pdfjs = typeof import("pdfjs-dist/legacy/build/pdf.mjs");

/** Files a PDF read below this size are passed whole; larger ones are read
 * in ranges, so only the parts drawn are ever held. */
const WHOLE_FILE_MAX = 1024 * 1024;
const RANGE_CHUNK = 128 * 1024;
/** Mirrors PDF_READ_MAX in src-tauri/src/modules/fs/assets.rs. */
const READ_MAX = 4 * 1024 * 1024;
/** The worker outlives the last document briefly, so reopening a PDF (a
 * reload after a save, a tab switch back) does not re-parse its script. */
const WORKER_IDLE_MS = 30_000;

export type PdfStat = { size: number; mtime: number };

function assetBase(): string {
  return new URL("/pdfjs/", window.location.href).href;
}

let pdfjs: Promise<Pdfjs> | null = null;
function loadPdfjs(): Promise<Pdfjs> {
  pdfjs ??= import("pdfjs-dist/legacy/build/pdf.mjs").then((m) => {
    m.GlobalWorkerOptions.workerSrc = `${assetBase()}pdf.worker.min.mjs`;
    return m;
  });
  return pdfjs;
}

let worker: PDFWorker | null = null;
let workerUsers = 0;
let idleTimer: ReturnType<typeof setTimeout> | null = null;

function acquireWorker(m: Pdfjs): PDFWorker {
  workerUsers++;
  if (idleTimer) {
    clearTimeout(idleTimer);
    idleTimer = null;
  }
  if (!worker || worker.destroyed) worker = new m.PDFWorker();
  return worker;
}

function releaseWorker() {
  workerUsers = Math.max(0, workerUsers - 1);
  if (workerUsers > 0 || idleTimer) return;
  idleTimer = setTimeout(() => {
    idleTimer = null;
    if (workerUsers === 0) {
      worker?.destroy();
      worker = null;
    }
  }, WORKER_IDLE_MS);
}

export function statPdf(token: string): Promise<PdfStat> {
  return invoke<PdfStat>("asset_pdf_stat", { token });
}

/** Bytes `[offset, offset + length)` of the granted PDF, in reads of at most
 * `READ_MAX`. Fails with "changed" when the file differs from `stat`. */
export async function readPdfRange(
  token: string,
  stat: PdfStat,
  offset: number,
  length: number,
): Promise<Uint8Array> {
  const out = new Uint8Array(length);
  for (let at = 0; at < length; at += READ_MAX) {
    const n = Math.min(READ_MAX, length - at);
    const part = await invoke<ArrayBuffer>("asset_pdf_read", {
      token,
      offset: offset + at,
      length: n,
      size: stat.size,
      mtime: stat.mtime,
    });
    if (part.byteLength !== n) throw new Error("changed");
    out.set(new Uint8Array(part), at);
  }
  return out;
}

export type OpenedPdf = {
  doc: PDFDocumentProxy;
  stat: PdfStat;
  destroy: () => void;
};

export class PdfPasswordError extends Error {
  constructor(readonly incorrect: boolean) {
    super(incorrect ? "Incorrect password" : "Password required");
  }
}

/**
 * Opens the PDF behind an asset grant `token`. `onFailure` reports a range
 * read that failed after opening (typically the file changed on disk).
 * Rejects with `PdfPasswordError` when the document is encrypted and
 * `password` is missing or wrong.
 */
export async function openPdf(
  token: string,
  options: { password?: string; onFailure: (error: unknown) => void },
): Promise<OpenedPdf> {
  const m = await loadPdfjs();
  const stat = await statPdf(token);
  const base = assetBase();
  const common = {
    cMapUrl: `${base}cmaps/`,
    cMapPacked: true,
    standardFontDataUrl: `${base}standard_fonts/`,
    wasmUrl: `${base}wasm/`,
    iccUrl: `${base}iccs/`,
    // The app's CSP has no 'unsafe-eval'; don't let pdf.js probe for it.
    isEvalSupported: false,
    enableXfa: false,
    password: options.password,
  };

  let source: Parameters<Pdfjs["getDocument"]>[0];
  if (stat.size <= WHOLE_FILE_MAX) {
    source = {
      ...common,
      data: await readPdfRange(token, stat, 0, stat.size),
    };
  } else {
    const initial = await readPdfRange(token, stat, 0, RANGE_CHUNK);
    class IpcRange extends m.PDFDataRangeTransport {
      override requestDataRange(begin: number, end: number) {
        readPdfRange(token, stat, begin, end - begin).then(
          (chunk) => this.onDataRange(begin, chunk),
          options.onFailure,
        );
      }
    }
    source = {
      ...common,
      range: new IpcRange(stat.size, initial),
      rangeChunkSize: RANGE_CHUNK,
      // Never pull the rest of the file in the background.
      disableAutoFetch: true,
      disableStream: true,
    };
  }

  const pdfWorker = acquireWorker(m);
  const task = m.getDocument({ ...source, worker: pdfWorker });
  let released = false;
  const release = () => {
    if (released) return;
    released = true;
    void task.destroy();
    releaseWorker();
  };
  let passwordError: PdfPasswordError | null = null;
  // Asked for a password: end this task (its promise rejects) and let the
  // view ask the user, then open again with it.
  task.onPassword = (_update: unknown, reason: number) => {
    passwordError = new PdfPasswordError(
      reason === m.PasswordResponses.INCORRECT_PASSWORD,
    );
    release();
  };
  try {
    const doc = await task.promise;
    return { doc, stat, destroy: release };
  } catch (error) {
    release();
    throw passwordError ?? error;
  }
}
