# Architecture notes

## Large files

New and rewritten Rust files stay under about 600 lines; a module that grows past that becomes a
folder (`ingest/`, `identifier/`, `fingerprinting/`). A few existing files are still larger. Each
was already over or at the limit before the identification work, which changed only a few lines
in them; splitting them belongs to the planned crate extraction and handler cleanup (Cycles 10 and
11), not to a feature change.

| File | Lines | Why it is still one file |
| --- | --- | --- |
| `crates/prism-worker-lib/src/routes/catalog.rs` | 1132 | Item, album, series and home handlers that share row-to-DTO helpers. It shrank from 1161 when Pending moved to `routes/pending.rs`; the rest moves out with the handler cleanup. |
| `crates/prism-db/src/repos/catalog.rs` | 962 | The catalog queries in one place; a split by table waits for the crate extraction. |
| `crates/prism-protocol/src/dto.rs` | 664 | API types in one module so the OpenAPI schema list stays in one place. Gained a few optional fields (additive). |
| `crates/prism-worker-lib/src/routes/admin.rs` | 635 | Admin handlers (settings, sources, connections, libraries, users). Gained one line (the source DTO field); the new source-switch and re-identify routes went to `routes/identification.rs` instead. |
| `crates/prism-protocol/src/phase3.rs` | 608 | Phase 3 API types; crossed 600 with the feature-settings field and the re-identify job type. |

Integration tests under `crates/prism-worker-lib/tests/` are long by nature (each file is one
end-to-end scenario with its fixtures) and are not held to the limit.
