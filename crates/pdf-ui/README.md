# Embedding the Syntra PDF reader

The host owns file access, permissions, window lifecycle, toolbar commands and save confirmation.
Use `syntra_pdf_ui::reader` to compose the host's controls and workspace.
Mount `page` with a raster layer, a `Cage<PageText>` and an overlay for annotations
or magnified detail. A sheet needs relative positioning, a definite size and the
same aspect ratio as the rendered page. Apply `TEXT_CSS` once and load
`TEXT_LAYOUT` in the host's script scope. Call `fitPdfText(sheet)` after
the text nodes have mounted and whenever the displayed size changes.

## Native

Open the document with `syntra_pdf_core::hayro::hayro_syntax::Pdf`.
On a worker thread, call `syntra_pdf_core::preview` or `raster` and
`PageText::from_page` for the same page. Only transfer the current page to
the UI. Use `edit` to create a new candidate and reopen it before updating
history or writing to disk. Text insertion takes a static TrueType font.
The engine never writes to a file itself.

## Browser

The web app loads the separate release build of `syntra-pdf-core` inside
a module worker. It sends page dimensions, display-space text runs and
RGBA pixels to the host. The frontend's page component updates the Glory
text layer. The browser adapter handles Canvas, worker messaging, thumbnail
visibility and input events. The host retains its local OCR worker, ETag
checks, version history and conversion API.

## Verification

- `cargo test --release -p syntra-pdf-core`
- `cargo run --release -p syntra-pdf-core --example measure -- sample.pdf`
- `node --test crates/frontend/tests/pdf-ocr.test.mjs`
- `pwsh scripts/test-e2e.ps1 -Project ui-tests -Grep pdf.ui.spec.ts`

The native measurement excludes I/O, windowing and PNG transport. Browser
timings include worker transfer and painting and should be reported separately.
