# Document harness

Renders the real document view and editor (the `document` tab for `.docx`
files) in a plain browser, with `docx_open` answered from fixtures the Rust
parser produced, so page layout, lists, tables, images and editing can be
checked without building the app. `docx_save` writes nothing: each request is
kept in `window.__documentHarness.saves` (feed one to `docx::save::rewrite` in
a throwaway Rust test to check it end to end) and the fixture comes back as
the saved document.

```sh
node_modules/.bin/vite --config scripts/document-harness/vite.config.ts
```

Then open http://localhost:5199 (`?doc=editable` is the default; `?doc=styled`
has merged cells, tracked changes and notes; `?doc=textutil` was written by
macOS `textutil`). Every image part is served as `fixtures/image1.png`.

To add a fixture, serialize `docx::open_path(path)` with `serde_json` from a
throwaway test in `src-tauri/src/modules/docx/tests.rs` and save it here.

Pictures: staging is answered without the backend (every staged picture shows
as `fixtures/image1.png`, 240 by 120; requests are kept in
`window.__documentHarness.staged`). `__documentHarness.osDrop(paths, x, y)`
simulates a native OS file drop and `__documentHarness.explorerDrop` is the
path drop target the file explorer's drag uses.

