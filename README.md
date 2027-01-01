# Syntra Office

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="static/icons/syntra-wordmark-dark.svg">
  <img src="static/icons/syntra-wordmark.svg" width="112" height="112" alt="Syntra Office">
</picture>

[English](README.md) | [中文](README_ZH.md)

A full-featured, open-source office suite built entirely in Rust. Syntra Office provides document editing, spreadsheets, presentations, and whiteboard collaboration — all powered by a high-performance Rust stack.

## Features

### Document Editors

- **Writer** — Rich text document editor (similar to Word/Google Docs)
  - Bold, italic, underline, strikethrough, superscript/subscript
  - Headings (H1–H6), paragraphs, block quotes
  - Ordered and unordered lists with nesting
  - Tables with merge cells, column/row spans
  - Image insertion, hyperlinks
  - Code blocks with syntax highlighting
  - Page layout (margins, orientation, paper size)
  - Word count, find & replace

- **Calc** — Spreadsheet editor (similar to Excel/Google Sheets)
  - Cell editing with types: text, numbers, dates, booleans
  - Formula support (SUM, AVG, COUNT, IF, VLOOKUP, etc.)
  - Cell formatting: fonts, colors, borders, alignment, number formats
  - Multiple sheets per workbook
  - A1 notation cell references
  - Column/row resize, insert, delete
  - Freeze panes, merged cells
  - Conditional formatting
  - Sorting and filtering
  - Charts (bar, line, pie, doughnut, scatter, area)

- **Slides** — Presentation editor (similar to PowerPoint/Google Slides)
  - Slide creation with multiple layouts (title, two-column, blank, etc.)
  - Text boxes, images, shapes (12+ types)
  - Charts and data visualization
  - Slide transitions (fade, slide, zoom, flip, etc.)
  - Speaker notes
  - Presentation mode
  - Slide master / templates
  - Drag-and-drop reordering

- **Whiteboard** — Freeform drawing canvas
  - Freehand pen with pressure sensitivity
  - Shape tools (rectangle, circle, line, arrow)
  - Text tool
  - Eraser
  - Multiple layers with opacity control
  - Export to PNG/SVG

### Collaboration

- Real-time collaborative editing via WebSocket
- Durable versioned snapshots and operational transformation, with explicit conflict recovery that preserves local edits
- In a Calc conflict, **Download both versions** saves the common base, local edits and server snapshot in one JSON file. Choose **Import recovery** in Calc, then **Copy base**, **Copy local** or **Copy server** to create an independent document. Only the selected workbook is uploaded. Resolve unsaved edits in the current document before following **Open recovered copy**.
- Live cursor presence — see other users editing
- User awareness (who's viewing/editing)
- Comments and annotations with @mentions
- Threaded comment replies, resolve/unresolve

### File Management

- Upload, download, move, rename, delete files
- Folder hierarchy with nested navigation
- Trash / recycle bin with restore
- Share individual files with users or groups, or create public file download links. A recipient who opens a shared folder sees the children they have access to. A write grant permits renaming that folder. Creating children requires private folder ownership or room editing rights.
- Moving an item to Trash suspends its directed shares. Restoring the item reactivates grants that are still valid.
- Permission levels: Read, Write, Admin
- Storage quotas per user

### Version History

- Auto-save with version snapshots
- Browse and compare versions
- Restore any previous version
- Optional version labeling

### Export & Import

| Format   | Writer | Calc | Slides | Whiteboard |
|----------|--------|------|--------|------------|
| PDF      | Export | Export | Export | Export    |
| HTML     | Export | —    | —      | —          |
| Markdown | Export | —    | —      | —          |
| CSV      | —      | Both | —      | —          |
| JSON     | Both   | Both | Both   | Both       |
| DOCX     | Both | — | — | — |
| XLSX     | — | Both | — | — |
| PPTX     | — | — | Element import/export (subset) | — |
| PNG      | —      | —    | —      | Browser export |
| SVG      | —      | —    | —      | Browser export |

`GET /api/v1/capabilities` lists export extensions for each editor under `data.features.exports`. Use the `server` list for document export requests. The `browser` list covers local toolbar actions.

Calc exports the active sheet to CSV. Use `POST /api/v1/documents/{id}/export/csv?sheet_id={uuid}` or pass `file_id`, `target_format: "csv"` and `sheet_id` in the JSON body of `POST /api/v1/convert`. Omitting the sheet ID selects only the first visible sheet and returns an `X-Syntra-Warning` download header or a job `warning`. A missing target sheet fails the export. CSV contains recalculated values. Use XLSX to keep formulas and multiple sheets.

### Native copies and Writer text exports

To import a JSON export, send its parsed object as `initial_content` in `POST /api/v1/documents`, together with `name` and the matching `document_type` (`writer`, `calc`, `slides` or `whiteboard`). Omit the field to create a blank document. A copy gets a new document ID and starts at version 1. Internal IDs stay intact so references still resolve. Calc structural collaboration history belongs to the original. The server rejects explicit nulls, invalid snapshots and mismatched types.

Writer TXT, HTML and Markdown downloads show the final text with pending changes accepted for that download. The source remains unchanged. Use DOCX or JSON to retain tracked changes. TXT includes list numbers and link destinations. The Markdown reader must allow inline HTML to display styled text, merged cells and nested tables.

### PDF support

- Upload a PDF and open it directly from Files. The local viewer supports page navigation, zoom, selectable text and search, including password-protected reading.
- Add text (including Chinese), highlight areas, rotate, reorder or delete pages, undo changes and save a new version. Saves require the current ETag and editor permission; the original remains downloadable. To rewrite existing body text, convert the PDF to a separate private Writer document.
- Text-layer PDFs convert natively. Scanned and mixed PDFs use bundled English/Chinese OCR in the browser, with progress and cancellation. Review recognized text, especially formulas and tables; conversion does not reproduce the PDF's fixed page layout or embedded illustrations.
- Writer, Calc, Slides and Whiteboard export real PDFs with embedded images, Chinese fonts and page layout. Server printing requires an installed Chrome, Chromium or Edge; set `SYNTRA_PDF_BROWSER` to an executable when automatic discovery is insufficient. Browser sandboxing stays enabled. The Docker image includes Chromium and runs as a non-root user.
- Build browser assets with Node 22.13 or newer. The Rust PDF worker, Glory reader, OCR workers/languages and an OFL CJK font are bundled by `scripts/build-frontend.ps1`; runtime viewing and OCR do not use an external document service or CDN. Processing limits are 32 MiB and 500 pages per source, with at most 50 scanned pages in one OCR conversion.

The authenticated PDF API is `GET/PUT /api/v1/files/{id}/pdf` (use `If-Match` for saves), `POST .../pdf/convert` (`expected_etag`, optional `ocr_pages`) and `POST .../pdf/restore` (`expected_etag`, `version_number`). `GET .../pdf?version=0` returns the original. Existing `/documents/{id}/export/pdf` and `/convert` jobs support PDF output; text-layer PDF sources also support conversion jobs to DOCX, HTML, Markdown, text or native JSON.

### Search

- Search document names and visible text, including words split across formatting runs
- Filter by document type
- Content-aware search result snippets
- Paginated global results and folder-specific filename filtering

### Notifications

- In-app notifications (share, comment, mention, system)
- WebSocket push notifications
- Mark as read / mark all read

### Admin Panel

- User management (create, edit roles, delete)
- System-wide storage usage dashboard
- Activity audit logs
- System settings configuration

## Tech Stack

| Layer | Technology | Purpose |
|-------|-----------|---------|
| Backend | [Salvo](https://salvo.rs) | High-performance Rust web framework |
| Frontend | [Glory](https://glory.rs) + [Sapid](https://github.com/sapid-ui/sapid) | Semantic Rust widgets and WebAssembly browser host |
| Database | Diesel + diesel-async + SQLite | Short asynchronous query leases and transactions |
| Auth | JWT + Argon2 | Stateless authentication + secure hashing |
| Real-time | WebSocket + durable versions and conditional commits | Online synchronization and explicit conflict recovery |
| Search | SQLite | Transactionally consistent name/content search |
| Config | [Figment](https://github.com/SergioBenitez/Figment) | Layered configuration (TOML + env) |
| Logging | [tracing](https://github.com/tokio-rs/tracing) | Structured, async-aware logging |

## Project Structure

```
syntra/
├── Cargo.toml                  # Workspace root
├── crates/
│   ├── core/                   # Shared wire types, error responses and DTOs
│   ├── server/                 # Salvo backend (REST API + WebSocket)
│   ├── frontend/               # Glory + Sapid web frontend
│   ├── doc-engine/             # Document models (Writer, Calc, Slides, Whiteboard)
│   ├── collab/                 # Real-time collaboration engine (CRDT/OT)
│   ├── print/                  # Shared browser print and PDF layout
│   └── export/                 # Export/import (HTML, Markdown, CSV, etc.)
├── config/                     # Configuration files (default.toml, production.toml)
├── static/                     # Static assets
├── docker/                     # Dockerfile + docker-compose.yml
└── .github/workflows/          # CI/CD pipelines
```

## Getting Started

### Prerequisites

- [Rust](https://rustup.rs/) 1.99+ (edition 2024)
- SQLite 3 (bundled with Diesel)
- [Git](https://git-scm.com/) to clone the repository
- `wasm32-unknown-unknown` and wasm-bindgen-cli matching the version in `Cargo.lock`

### Quick Start

```powershell
# Clone the repository
git clone https://github.com/taidge/syntra.git
cd syntra

# Build the Glory + Sapid browser app, then start the backend
rustup target add wasm32-unknown-unknown
pwsh ./scripts/dev.ps1
```

Open `http://localhost:3000`. The server serves the API and browser app from the same origin.
Builds respect the caller's environment and normal Cargo configuration. Scripts do not redirect CARGO_HOME, target, or TEMP/TMP.
The scripts use this workspace's Cargo metadata to find `target_directory`. Browser assets go into `syntra-web` for debug builds and `syntra-web-release` for release builds. Run `node crates/frontend/web-manifest.mjs <web-root>` to verify the paths and SHA-256 digests against the build manifest.
Build separately with pwsh ./scripts/build-frontend.ps1, then pwsh ./scripts/dev.ps1 -SkipFrontendBuild.
-OutputDirectory selects browser asset output without changing compiler caches or temporary directories.
Install wasm-bindgen-cli matching Cargo.lock before running the scripts.

Office import and export use standard OOXML parts. Native document snapshots are stored separately as JSON.

Editing a Strict DOCX, XLSX or PPTX produces a Transitional file. Syntra retains company, manager, template name, presentation format and hyperlink base where present. Check these fields before sharing a copy. Syntra regenerates sheet titles and slide and notes counts for files with extended properties. Keep the original for signatures, source application details and other statistics. See the [LibreOffice round-trip checks](tests/office/README.md#strict-扩展属性) for differences after saving in another application.

After uploading a DOCX, XLSX or PPTX file, check `data.document_id` to confirm that an editable copy exists. If import fails or the file uses an [original-only format](tests/office/README.md), download the original bytes from `data.original_download_url`. Inspect `data.diagnostics` for errors, approximations and omissions. Successful exports with warnings include a Base64-encoded UTF-8 JSON array in the `X-Syntra-Diagnostics` header.
External DOCX preserves explicit page breaks, table shading/column widths/cell margins/vertical alignment/horizontal and vertical merges, inline image paragraph alignment, running header/footer text with page numbers, and separate Latin/CJK fonts. Theme fonts respect document theme languages and override explicit fallback names; default text languages survive standard export. Imported paragraph and list spacing uses available font metrics in the editor and PDF export; unsupported fonts fall back to the existing layout. Standard DOCX export carries these supported properties without relying on the native custom part.

External PPTX imports actual slide order and page dimensions, inherited placeholder bounds and master/layout decorations, styled text runs and safe hyperlinks, positioned shapes/groups, embedded images with crop/rotation, native tables with merged cells/borders/fills/alignment, supported chart data and titles/legends/axes/data labels, notes, transitions and basic animation timing. For embedded WAV transition sounds, the editor can toggle looping, remove a sound or stop the preceding slide’s sound. [Playback checks](tests/office/README.md#转场声音) distinguish the exported instructions from the behavior of the slideshow application. The editor and PDF export share chart rendering, and representable content is exported through standard Office parts. Embedded video media and geometry are retained for export; the editing canvas shows a placeholder and does not play the full PowerPoint animation timeline. Complex paragraph layout, custom paths, mirroring, SmartArt/OLE and unsupported visual effects may be approximated or omitted, with specific import warnings and the uploaded original available for download.

Calc supports dynamic arrays rooted at `SEQUENCE` and spill references such as `SUM(C2#)`. Recalculation expands up to 100,000 cells across a workbook. Occupied cells and merged ranges cause `#SPILL!`. Removing the obstruction restores the results. XLSX carries dynamic array metadata and cached values. The cache uses `#VALUE!` for `#SPILL!` and `#CALC!` until recalculation. Other dynamic array functions do not resize automatically.

XLSX preserves plain-text notes and threaded conversations when cells move. Reply links, reviewer identities, resolution state and mentions survive a Syntra export and reimport. Calc does not edit replies or send notifications. Note boxes are regenerated. Keep the original file for custom note formatting and positioning. See the [threaded comment checks](tests/office/README.md#xlsx-线程批注) for losses observed after saving in LibreOffice.

External XLSX imports cell styles/theme colors, ISO and serial dates, row/column dimensions, frozen panes, rectangular named ranges, supported validation/conditional-format rules, anchored bitmap images/charts and simple pivots. The Calc grid displays common Office number-format codes (including currency, percentages, dates and negative sections), wrapping, vertical alignment, border styles and drawing overlays. PDF printing uses the same pixel dimensions and drawing anchors. Chart bindings refresh from same-sheet rectangular ranges; other bindings retain cached series with warnings. Pivot reports support one row field, one measure (sum, count or average) and multiple single- or multi-select page filters. Use Tools → Data tools → Refresh pivot on the report sheet, or select the full source including the headings and appended rows to refresh linked reports. Unsupported axes and calculated filters retain cached worksheet values with an import warning. Standard pivot export requires a source header row and a target heading row before their data. Calc evaluates custom validation formulas against proposed values before writing, including relative, absolute and cross-sheet references. Formula errors reject the entire batch. Unsupported vector drawings/table/filter/visibility/print/rich-text features produce warnings when encountered.

External media is never fetched automatically. Embedded media is limited to 2 MiB per object and 8 MiB per imported presentation before base64 encoding; document JSON is limited to 20 MiB. ZIP/XML expansion, chart-point expansion and numeric geometry also have explicit budgets. The original upload retains content outside this supported subset.
Document saves and version restores require expected_version; conflicts return 409. Chunk uploads require an explicit chunk_index starting at 1.
Collaboration does not provide offline CRDT merging.

Run pwsh ./scripts/package.ps1 to generate a complete ZIP containing the server, configuration samples and browser assets under metadata's target_directory/dist.
Run pwsh ./scripts/test-package.ps1 -BrowserTests to verify the ZIP from a source-free directory, including login, saving, and recovery after a process restart.
Run pwsh ./scripts/test-e2e.ps1 for the full HTTP and browser suite after installing the e2e dependencies and Playwright Chromium. Each run uses its own database, storage and loopback port beneath the workspace target directory.

Run `pwsh ./scripts/test-e2e.ps1 -Project ui-tests -Grep "two browser sessions" -Seed 2718` to shuffle the two-session tests and run them sequentially against one server. The same test list and seed reproduce the order recorded in `order-2718.txt` under the artifacts directory. Omit the seed for normal parallel execution.


### Storage maintenance

`[maintenance]` in `config/default.toml` controls history retention and object reconciliation. Ordinary history converges in batches to the newest 100 versions within 30 days by default; original uploads, current snapshots and bounded active collaboration bases are protected. Physical deletion is asynchronous. When the database's deferred deletion queue reaches 1024 objects, new object writes are rejected until cleanup makes progress; this counts objects, not disk bytes.

New writes register ownership before object I/O. Unknown legacy objects are preserved by default. Enable `reconcile_legacy_dedicated_namespace` only when one metadata database exclusively owns the entire S3 bucket or local storage root. Independent databases must use different physical keys; running divergent copies of the same database against shared original keys is unsupported. Uploads use the configured idle/total body deadlines; chunk sessions reserve quota, permit at most 4096 chunks of up to 8 MiB, and return their limits when created.

### Database snapshots and blob backups

The admin backup endpoints create SQLite database snapshots only. They do not copy local storage or S3 objects, or preserve blobs referenced by older snapshots. Restoring a SQLite snapshot alone cannot guarantee file recovery: garbage collection can already have deleted objects that the live database no longer references.

Coordinate database and blob backups and restore them together, preserving the object keys referenced by the database snapshot. For a cold backup, stop every writer and garbage collector before copying SQLite, its WAL if present, and the matching objects. Restore into a fresh location and verify downloads before directing traffic to it.

Run `python scripts/test-disaster-recovery.py` with a native release ZIP to rehearse this procedure with isolated local storage. The drill restores into a fresh instance, checks current content, version history and original bytes, and detects missing or altered blobs with a SHA-256 manifest.

### Frontend dependencies

Cargo resolves [Glory](https://crates.io/crates/glory) and [Sapid](https://crates.io/crates/sapid) from crates.io.
Builds use the versions in `Cargo.lock` and ship the Sapid stylesheet from the resolved crate.
Use `cargo update -p glory -p sapid` to update within the versions allowed by `Cargo.toml`.

### Configuration

Database queries use Diesel and diesel-async's SQLite adapter. Request handlers
keep cheap provider handles; each SQL operation leases a connection only while it runs.
Explicit transactions share one lease. SQLite work runs on blocking workers, and cancelled
or timed-out work retains its bounded admission until cleanup finishes.

The `[database]` settings default to `max_connections = 5`, `checkout_timeout_ms = 3000`,
`operation_timeout_ms = 15000`, and `busy_timeout_ms = 3000`. Admission is bounded to twice
the connection count, including waiters and cleanup. SQLite connections use WAL.
The admin monitoring JSON and Prometheus endpoint expose connection, idle, admission,
and cumulative checkout metrics.

Configuration is loaded from layered sources:

1. `config/default.toml` — Base defaults
2. `config/production.toml` — Production overrides
3. Environment variables — Highest priority (prefixed with `SYNTRA_`)

On upgrade, `SYNTRA_` values take precedence over the legacy environment variables. If only the old default SQLite file exists, Syntra Office continues to
open it in place. Keep the existing storage volume mounted when replacing a
container. Prometheus queries should use the new `syntra_` metric prefix.

Rate limits use independent per-IP budgets for API endpoints, `/assets/`, and
page/shell requests. Each uses `[rate_limit].max_requests` within its fixed
`window_seconds` window (production defaults: 100 requests / 60 seconds).
Authenticated API requests also have a per-user budget. Exhausting an IP budget
returns 429 before querying IP rules; requests within that budget still enforce
those rules. Forwarded IP headers are ignored unless `trust_forwarded_headers` is enabled
for a trusted proxy.

Key settings:

```toml
[server]
host = "0.0.0.0"
port = 3000

[database]
url = "sqlite://data/syntra.db?mode=rwc"

[auth]
jwt_secret = "change-me-in-production"
jwt_expiry_hours = 24

[storage]
base_path = "data/files"
max_upload_size_mb = 100
default_quota_mb = 5120        # 5 GB per user
```

### Docker

Before building, verify the Docker builder stores its data on D: or remotely; Cargo artifact placement does not establish Docker cache placement.

```bash
# Build and run with Docker Compose
cd docker
export JWT_SECRET="$(openssl rand -hex 32)"
docker compose up -d

# Or build the image directly from the repository root
cd ..
docker build -t syntra -f docker/Dockerfile .
docker run -p 3000:8080 -e JWT_SECRET -v syntra-data:/data syntra
```

## API Reference

### Authentication

| Method | Endpoint | Description |
|--------|----------|-------------|
| POST | `/api/v1/auth/register` | Register a new user |
| POST | `/api/v1/auth/login` | Login and receive JWT |
| GET | `/api/v1/auth/me` | Get current user profile |

### Files

| Method | Endpoint | Description |
|--------|----------|-------------|
| GET | `/api/v1/files` | List files (with pagination) |
| POST | `/api/v1/files/upload` | Upload a file (multipart) |
| GET | `/api/v1/files/:id` | Get file metadata |
| PUT | `/api/v1/files/:id` | Rename a file |
| DELETE | `/api/v1/files/:id` | Move file to trash |
| POST | `/api/v1/files/:id/move` | Move file to another folder |
| GET | `/api/v1/files/:id/download` | Download file content |

### Folders

| Method | Endpoint | Description |
|--------|----------|-------------|
| POST | `/api/v1/folders` | Create a folder |
| GET | `/api/v1/folders/:id` | Get folder metadata |
| GET | `/api/v1/folders/:id/children` | List folder contents |
| PUT | `/api/v1/folders/:id` | Rename a folder |
| DELETE | `/api/v1/folders/:id` | Delete a folder |

### Documents

| Method | Endpoint | Description |
|--------|----------|-------------|
| POST | `/api/v1/documents` | Create a document |
| GET | `/api/v1/documents/:id` | Get document with content |
| PUT | `/api/v1/documents/:id` | Update document content |
| DELETE | `/api/v1/documents/:id` | Delete a document |
| GET | `/api/v1/documents/:id/content` | Get document content only |
| POST | `/api/v1/documents/:id/export/:format` | Export document |
| GET | `/api/v1/documents/:id/versions` | List version history |
| POST | `/api/v1/documents/:id/restore/:version_id` | Restore a version |

### Sharing

| Method | Endpoint | Description |
|--------|----------|-------------|
| POST | `/api/v1/shares` | Create a share |
| GET | `/api/v1/shares/:id` | Get share details |
| PUT | `/api/v1/shares/:id` | Update share permissions |
| DELETE | `/api/v1/shares/:id` | Remove a share |
| GET | `/api/v1/shares/file/:file_id` | List shares for a file |

### Comments

| Method | Endpoint | Description |
|--------|----------|-------------|
| GET | `/api/v1/documents/:id/comments` | List comments |
| POST | `/api/v1/documents/:id/comments` | Add a comment |
| PUT | `/api/v1/comments/:id` | Edit a comment |
| DELETE | `/api/v1/comments/:id` | Delete a comment |
| POST | `/api/v1/comments/:id/resolve` | Resolve a comment |

### Search

| Method | Endpoint | Description |
|--------|----------|-------------|
| GET | `/api/v1/search?q=...` | Search documents |

### Notifications

| Method | Endpoint | Description |
|--------|----------|-------------|
| GET | `/api/v1/notifications` | List notifications |
| PUT | `/api/v1/notifications/:id/read` | Mark as read |
| PUT | `/api/v1/notifications/read-all` | Mark all as read |
| DELETE | `/api/v1/notifications/:id` | Delete notification |

### Admin

| Method | Endpoint | Description |
|--------|----------|-------------|
| GET | `/api/v1/admin/stats` | System statistics |
| GET | `/api/v1/admin/users` | List all users |
| GET | `/api/v1/admin/activity` | Activity audit log |

### WebSocket

| Endpoint | Description |
|----------|-------------|
| `WS /api/v1/ws/collab/:document_id` | Real-time document collaboration |

## Development

### Build

```bash
# Check all crates compile
cargo check --workspace

# Build all crates
cargo build --workspace

# Build release
cargo build --release -p syntra-server
```

### Test

```bash
# Run all tests
cargo test --workspace

# Run tests for a specific crate
cargo test -p syntra-doc-engine
cargo test -p syntra-collab
cargo test -p syntra-export
```

Run `cargo test --locked -p syntra-server --lib backlog_recovers_after_lease_outage -- --ignored --nocapture` to exercise 10,000 queued jobs in an isolated SQLite database. A write lock outlasts the 120-second lease. Two workers claim jobs and publish synthetic conversion results. The measured recovery time covers scheduling and database operations. Admin metrics expose the oldest pending job age in `syntra_conversion_oldest_pending_seconds`, reclaims across retained jobs in `syntra_conversion_reclaims`, and failures by stage in `syntra_conversion_failures`.

### Lint & Format

```bash
# Format code
cargo fmt

# Run clippy
cargo clippy --locked --workspace --all-targets --no-deps --features syntra-frontend/ssr -- -D warnings
```

### Database Migrations

The server embeds [the schema](crates/server/src/baseline.sql) and applies pending [migration batches](crates/server/src/migrations.rs) in one transaction at startup. Append new batches without editing published SQL. Back up unversioned databases before upgrading. Only an exact schema match is adopted automatically. Import older data into a new database.

Batch 6 enforces unique usernames. Before upgrading, check for duplicates with
`SELECT username, COUNT(*) FROM users GROUP BY username HAVING COUNT(*) > 1`.
If any exist, back up the database and resolve each duplicate with the account owners before starting the server. The migration rolls back on a conflict and leaves all account IDs and names intact.

## Architecture

### Backend (Salvo)

The backend follows a layered architecture:

1. **Handlers** — HTTP request handlers (extract params, call services, return responses)
2. **Services** — Business logic (storage, search, etc.)
3. **Middleware** — Cross-cutting concerns (JWT auth, logging, CORS)
4. **State** — Shared application state (database pool, config, collab manager)

### Frontend (Glory + Sapid)

The frontend uses handwritten Glory widgets, Cage/Bond state and Sapid controls. Native links
preserve document URLs and browser history. Each page owns its tasks and listeners.

1. **Pages** — Route-level components (Home, Login, Dashboard, Writer, Calc, Slides, etc.)
2. **Components** — Reusable UI components (Navbar, Sidebar, Toolbar, FileList, Modal)
3. **State** — Application state management and API client

This branch uses the current local semantic APIs. Calc exposes selection modes,
range inputs and Fill actions for gestures the host does not expose. Writer's
rich editor supports bold, italic, code and links; other native formatting is
preserved, with separate controls for tables, lists, images and code blocks.
Complex slide objects can also be adjusted through the presentation JSON panel.

### Collaboration Engine

Real-time collaboration uses:

1. **WebSocket** — Low-latency bidirectional communication
2. **Operational Transform (OT)** — Conflict resolution for concurrent edits
3. **Session Manager** — Manages active editing sessions and participant awareness
4. **Broadcast Channels** — Efficient message fan-out to all participants

### Document Engine

Each document type has a rich structured model:

- **WriterDocument** — Block-based (paragraphs, headings, lists, tables, images, code blocks)
- **Workbook** — Sheet-based with sparse cell storage (HashMap), formulas, formatting
- **Presentation** — Slide-based with elements (text boxes, shapes, images, charts)
- **Whiteboard** — Layer-based with drawing elements (paths, shapes, text, images)

## Contributing

1. Fork the repository
2. Create a feature branch (`git checkout -b feature/amazing-feature`)
3. Commit your changes (`git commit -m 'Add amazing feature'`)
4. Push to the branch (`git push origin feature/amazing-feature`)
5. Open a Pull Request

Please ensure:
- Code passes `cargo fmt --check` and `cargo clippy`
- New features have tests
- Documentation is updated

## License

This project is dual-licensed under:

- [MIT License](LICENSE-MIT)
- [Apache License 2.0](LICENSE-APACHE)

You may choose either license at your option.

## Acknowledgments

- [Salvo](https://salvo.rs) — Fast and flexible Rust web framework
- [Glory](https://glory.rs) + [Sapid](https://github.com/sapid-ui/sapid) — Cross-platform UI framework for Rust
- [Diesel](https://diesel.rs/) — Typed SQL for Rust
- Inspired by [Collabora Online](https://www.collaboraoffice.com/) and [ONLYOFFICE](https://www.onlyoffice.com/)
