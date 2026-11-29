import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";
import { pdfjsAssets } from "../pdfjs-assets.mjs";
import { makePdf } from "./makePdf.mjs";

// Dev-only page that renders the PDF view in a plain browser, with the Tauri
// backend mocked (see main.tsx). Not part of the app build.
const root = fileURLToPath(new URL(".", import.meta.url));
const repo = path.resolve(root, "../..");
const fixtures: Record<string, Buffer> = {
  large: makePdf({ pages: 40, image: true }),
  small: makePdf({ pages: 3, image: false }),
};

export default defineConfig({
  root,
  cacheDir: path.join(os.tmpdir(), "terax-pdf-harness-vite"),
  plugins: [
    react(),
    tailwindcss(),
    pdfjsAssets(path.join(repo, "node_modules/pdfjs-dist")),
    {
      // The PDF bytes the mocked asset_pdf_* commands read from.
      name: "pdf-harness-fixture",
      configureServer(server) {
        server.middlewares.use("/__pdf", (req, res) => {
          const name = (req.url ?? "").replace(/^\//, "").split("?")[0];
          const pdf = fixtures[name];
          if (!pdf) {
            res.statusCode = 404;
            return res.end();
          }
          res.setHeader("Content-Type", "application/pdf");
          res.end(pdf);
        });
      },
    },
  ],
  server: {
    port: Number(process.env.TERAX_PDF_HARNESS_PORT ?? 5200),
    strictPort: true,
    fs: { allow: [repo] },
  },
  resolve: {
    alias: [{ find: "@", replacement: path.join(repo, "src") }],
  },
  define: { __TERAX_BENCH__: "false" },
});
