# PDF harness

Renders the real PDF view (`src/modules/pdf`) in a plain browser against a
synthetic PDF built by `makePdf.mjs`, with `asset_pdf_stat` and
`asset_pdf_read` answered from its bytes, so layout, zoom, text selection and
range loading can be checked without building the app.

```sh
node_modules/.bin/vite --config scripts/pdf-harness/vite.config.ts
```

Then open http://localhost:5200. `?pdf=large` (default) has 40 pages, a
landscape page 3 and a 1.4 MB picture on page 2, so it is read in ranges;
`?pdf=small` has 3 pages and is passed whole. Every range read is kept in
`window.__pdfHarness.reads`.
