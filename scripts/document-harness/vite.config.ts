import { readFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

// Dev-only page that renders the document view in a plain browser, with the
// Tauri backend mocked (see main.tsx). Not part of the app build.
const root = fileURLToPath(new URL(".", import.meta.url));
const repo = path.resolve(root, "../..");
const image = readFileSync(path.join(root, "fixtures/image1.png"));

export default defineConfig({
  root,
  cacheDir: path.join(os.tmpdir(), "terax-document-harness-vite"),
  plugins: [
    react(),
    tailwindcss(),
    {
      // Stands in for the asset protocol: every image part is one picture.
      name: "document-harness-media",
      configureServer(server) {
        server.middlewares.use("/__media", (_req, res) => {
          res.setHeader("Content-Type", "image/png");
          res.end(image);
        });
      },
    },
  ],
  server: {
    port: Number(process.env.TERAX_DOCUMENT_HARNESS_PORT ?? 5199),
    strictPort: true,
    fs: { allow: [repo] },
  },
  resolve: {
    alias: [{ find: "@", replacement: path.join(repo, "src") }],
  },
  define: { __TERAX_BENCH__: "false" },
});
