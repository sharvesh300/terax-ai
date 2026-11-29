// pdf.js reads its worker, CMaps (CJK text), standard fonts and image
// decoders (JPEG 2000, JBIG2, ICC) by URL at runtime. They are served as
// plain static files under /pdfjs/ instead of bundled chunks: none of them is
// parsed or fetched until a PDF needs it, and they stay out of the JS budgets.

import { createReadStream, readdirSync, readFileSync, statSync } from "node:fs";
import path from "node:path";

export const PDFJS_PUBLIC_PREFIX = "pdfjs/";

const DIRECTORIES = ["cmaps", "standard_fonts", "wasm", "iccs"];
const WORKER = "legacy/build/pdf.worker.min.mjs";

const TYPES = {
  ".mjs": "text/javascript",
  ".js": "text/javascript",
  ".wasm": "application/wasm",
  ".ttf": "font/ttf",
};

/** Published path (below /pdfjs/) → absolute source path. */
export function pdfjsFiles(packageDir) {
  const files = new Map([
    ["pdf.worker.min.mjs", path.join(packageDir, WORKER)],
  ]);
  for (const dir of DIRECTORIES) {
    for (const name of readdirSync(path.join(packageDir, dir))) {
      const source = path.join(packageDir, dir, name);
      if (statSync(source).isFile()) files.set(`${dir}/${name}`, source);
    }
  }
  return files;
}

/** Serves the files in dev and emits them into the build. */
export function pdfjsAssets(packageDir) {
  let files = null;
  const all = () => (files ??= pdfjsFiles(packageDir));
  return {
    name: "terax:pdfjs-assets",
    configureServer(server) {
      server.middlewares.use(`/${PDFJS_PUBLIC_PREFIX}`, (req, res, next) => {
        const name = decodeURIComponent((req.url ?? "").split("?")[0]).replace(
          /^\//,
          "",
        );
        const source = all().get(name);
        if (!source) return next();
        res.setHeader(
          "Content-Type",
          TYPES[path.extname(name)] ?? "application/octet-stream",
        );
        createReadStream(source).pipe(res);
      });
    },
    generateBundle() {
      for (const [name, source] of all()) {
        this.emitFile({
          type: "asset",
          fileName: `${PDFJS_PUBLIC_PREFIX}${name}`,
          source: readFileSync(source),
        });
      }
    },
  };
}
