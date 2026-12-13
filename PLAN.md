# PLAN — TypoRust

## Stack (chosen after prototyping)

| Concern | Choice | Why |
|---|---|---|
| Language | Rust 1.97 (MSVC x64) | Already installed; native, small, fast |
| UI | eframe/egui 0.38 (glow) | One small native window; immediate-mode grid works well with virtualised rows; handles DPI |
| Font parsing, shaping, rasterising | swash 0.2 | Reads font files directly (TTF/OTF/TTC/OTC, CFF, variable, colour), so fonts are **never installed or registered** with Windows or the UI toolkit |
| Index | SQLite (rusqlite, bundled) | Local, single file, WAL |
| Hash | BLAKE3 of file content + position in collection file + named style | Cache identity and deduplication |
| Local AI | Ollama / LM Studio / explicit OpenAI-compatible endpoint via ureq | All optional; loopback by default |

Prototype validation done before committing: dense scrolling at 1,916 typefaces,
per-typeface rasterisation (median 0.23 ms per specimen), DPI (renders at
physical pixels with `pixels_per_point`), symbol/RTL/collection handling.

## Milestones and acceptance checks

1. **Inventory + plan.** Done.
2. **Minimal app.** Enumerate fonts, actual specimens in a dense grid, live search, editable preview, persisted settings. *Check:* launched, screenshots inspected. Done.
3. **Index.** Folder scanning, SQLite, dedup, origin separation, coverage, manual categories surviving rescans. *Check:* integration tests. Done.
4. **Vision.** Provider adapters, specimen PNG, queue (pause/resume/cancel/retry), cache, review threshold. *Check:* fake-provider tests plus real Ollama inference. Done (accuracy limits documented).
5. **Benchmark.** ≥1,000 typefaces. Done: 1,916 typefaces (see PROGRESS.md).
6. **Edge-case verification.** Origins, symbol-only, uninstalled, TTC, invalid, unsupported, missing glyphs, overrides, offline, model failure, interrupted batches. Done (tests and manual runs). Mixed-DPI multi-monitor **not** verified (single display available).
7. **Release.** `scripts/package.ps1`, README, BUILD, LICENSE, PROGRESS. Done; not published or pushed.
8. **Feedback round 1.** *All fonts* as the default view (settings migration); large, resizable Settings with full-width category names; "Review threshold" replaced by "Apply AI results automatically when the model is at least N% sure"; step-by-step AI guide, 12-font trial batch with a results table and Accept / Reject / Clear; broad categories plus tags (slab, rounded, handwritten, blackletter moved to tags, old indexes migrated); tooltips stating action and permanence; temporary view of a folder or zip with persistent install marks and confirmed per-user install (the user explicitly asked for install, which lifts the initial read-only constraint for this one action); persistent font-name contrast slider. *Check:* 25 tests, screenshots. Done.
