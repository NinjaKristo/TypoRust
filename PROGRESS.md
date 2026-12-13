# PROGRESS — TypoRust 0.1.0 (2026-12-12)

Everything below was actually run on this machine (Windows 11, RTX 4090
24 GB). Raw numbers come from `examples/bench.rs`, `examples/vision_probe.rs`
and `examples/batch_real.rs`.

## Status

Working native Windows x64 app (`dist\TypoRust-0.1.0-windows-x64.zip`,
SHA-256 `9AACAD2535E30C5A2CC6F56E7B4BDB30C580C726BDC23EF51B8A788586D737DA`, exe 12.2 MB, portable).
Not published, pushed or committed. The Git repo is initialised but has no commits.

## Automated tests — `cargo test`: 26 integration + 5 layout + 1 grouping unit tests passed, 0 failed

Covers: Latin metadata; symbol fonts via cmap; symbol-cmap *text* fonts not
treated as symbols; all typefaces in a TTC collection; variable-font named styles; monospace;
non-Latin and historic scripts; missing glyphs marked (not substituted);
symbol glyph sample; clipping; specimen PNG; external-folder scan with
dedup / invalid / empty / `.fon` unsupported; manual override surviving
rescan; path pruning; category create/rename/merge/include; verdict
schema validation (invalid category, out-of-range confidence, prose-wrapped
JSON, System Fonts rejected); loopback-only endpoints; unreachable server;
cache key; fake-provider batch (ok/invalid/error, cache skip, retry); cancel;
settings with unknown/missing fields; settings migration to the *All fonts*
default; legacy narrow categories (slab, rounded, hand, blackletter) folded
into broad category + tag, including old manual choices; temporary view of a
folder and of a zip read in memory (nothing extracted, `__MACOSX` junk and
non-fonts ignored, unreadable files reported); per-user install into a
scratch folder and a scratch HKCU key (copy, registry value, identical file
skipped, name collision kept side by side, non-font refused).

## Benchmark — 1,916 typefaces (1,056 files)

Collection: installed fonts plus read-only external folders already on this
PC (Camoufox font cache, Illustrator AcadFonts, Photoshop PDFL fonts, two
identical matplotlib font folders). Not redistributable; reproduce with
`examples/bench.rs` on your own folders.

| Measure | Result |
|---|---|
| First full scan (hash + parse) | 776 ms (first-ever run with cold cache: 3,048 ms) |
| Rescan, nothing changed | 29 ms |
| Load index into UI model | 5 ms |
| Live filter over 1,916 typefaces | 0.44–0.51 ms per query |
| Specimen rasterisation @42 px | median 0.23 ms, p95 0.66 ms, max 21.6 ms |
| First screen (warm index, 855 visible typefaces) | 19–30 ms after process start |
| First screen (fresh install, scan running in background) | 256 ms |
| Dedup | 1,916 typefaces backed by 1,956 paths (matplotlib copies merged) |
| Origins | system 238 · installed 66 · external 1,612 |
| Rule categories | sans 440 · serif 105 · slab 19 · mono 69 · script 25 · rounded 10 · display 5 · symbols 87 · non-Latin 322 · **review 834** |
| Not loadable | 200 (192 legacy `.fon` bitmap fonts listed as unsupported, rest invalid) |

The ~100 ms live-filter target is met with a wide margin. Rendering uses a
10 ms per-frame budget with fixed cell sizes, so new rows fill in without
layout jumps. Scrolling was exercised manually; no frame-time instrumentation
was added, so "smooth" is an observation, not a measurement.

## GUI checks (screenshots inspected)

Round 5: the app icon (assets/icon.ico, drawn from shapes by
scripts/make_icon.py) is embedded in TypoRust.exe by build.rs and shown as
the window icon; the temporary-view bar reads "<path>  5077 families / 10577
files" for the 10 000-font test zip; clicking a family name in mark mode
marked all 11 "4114 Blaster" typefaces, a second click unmarked them, Ctrl+Z
restored them; a fresh data folder starts with the new default colours. The
five README screenshots in docs/screenshots were taken from a copy of the
data with a medium-blue page colour.

Round 4 (temporary view, "10000+ Fonts Collection.zip", 10 577 files, 812 MB
unpacked): opened in about 4 s; the bar shows the zip's full path; the 11
"4114 Blaster …" files (family names with Italic/Condensed/Laser/3D…) form
one "4114 Blaster · 11" card; click marked one, Shift+click marked the range
(4), Ctrl+Z went back to 1, Ctrl+Y to 4; after closing and restarting with no
arguments the zip reopened with the same 4 marks, also in List view.

Round 3 (views and colours): the app opens in Cards; families fill the
shortest column; at 40 px Bahnschrift (15 typefaces) split into 11 + 4 with a
"(continued)" card to the right; Categories view shows equal cards with 5
samples; "See other 46 →" opened Unclassified as cards with a *← Categories*
button and Backspace returned to the overview; the black-page/white-card
preset, the colour wheel (picked red) and the eyedropper (picked black from
the page, text switched to white) all applied live. A first test showed faint
specimens because the theme's card colour is translucent; fixed by
compositing theme colours before choosing the text colour.


Round 2 (after user feedback): an old settings file opened in *All fonts*
(1,916 typefaces); the category menu lists All fonts, All design fonts,
categories, System Fonts and tag views with counts; Settings opens large and
resizable with full-width category names; the AI section shows the 5-step
guide, the auto-apply percentage, and the results table (sample in its own
font, destination, tags, status, Accept/Reject); the font-name contrast slider
changes labels live and persists; a zip opened via `TypoRust.exe <zip>` shows
only its 8 fonts with "already installed" labels; mark mode marked 3 fonts
independently, marks survived an app restart, and the install confirmation
lists the files and the undo path. The final **Install** button was not
pressed on this PC (it would really install fonts); the install code path is
covered by the scratch-folder/scratch-registry test.

Round 1:

Light and dark themes; 3/4/8 columns and Auto (2 columns at 700 px width);
Ctrl+F then typing filters live; arrow keys move the selection and Enter
opens the details dialog; Settings dialog; RTL Hebrew/Arabic shaping;
symbol and non-Latin glyph samples; settings persist across launches;
portable mode writes beside the exe.

## Local vision models (real image inference, Ollama 0.40.22)

Discovery found 13 local vision-capable models via `/api/show` capabilities
(cloud models excluded). LM Studio was not running, so its adapter is tested
only against "unreachable".

Labelled set of 19 Windows fonts (`examples/vision_probe.rs`), prompt v3,
`num_ctx` 4096:

| Model | Correct | Mean time | Notes |
|---|---|---|---|
| qwen3.5:27b (16 GB, 100% GPU) | **14/19** | 3.6 s | 4 of 5 misses are monospace, which rules handle deterministically |
| Qwen3.8:27b | 11/19 | 2.0 s | calls several sans fonts "mono" |
| qwen3-vl:latest (8B) | 7–12/19 | 5.7–8.1 s | strong "serif" bias; several empty replies |
| gemma4:latest | 7/19 | 0.4–1.4 s | answers the same category for nearly every image. It appears not to use the image through this API. **Not recommended.** |

Recommendation for this machine: **qwen3.5:27b**, chosen by measured accuracy
and speed within 24 GB VRAM.

Findings that changed the code:
- Ollama loaded qwen3-vl with its default 262k context (46 GB, 53% on CPU,
  68–160 s per image). Requests now set `num_ctx: 4096`: 5.8 GB, 100% GPU,
  2–11 s.
- Ollama schema-constrained output (`format: <schema>`) plus a long prompt
  made answers worse. Plain JSON mode with an "observe, then decide" prompt
  is used instead; responses are still validated against the schema locally.
- Confidence is **not calibrated**: wrong answers came back at 0.90–0.95. The
  0.75 threshold therefore filters little. Monospace, symbols and non-Latin
  are never delegated to AI.

Real queue run (`batch_real`, qwen3.5:27b, 40 Needs Review typefaces): cancelled
after 45 s with 11 done; resume skipped those 11 and completed 29 more, with
0 failures.

## Verified edge cases

| Case | How |
|---|---|
| OS / installed / external origins kept separate; folder scan never yields System | test + bench origins |
| Symbol-only fonts, glyph samples | test + screenshot |
| Uninstalled fonts | external-folder scan (test, bench) |
| Multiple typefaces in a collection file, variable-font styles | tests |
| Invalid, empty, unsupported files | test |
| Unsupported glyphs | red outline, test |
| Persistent category overrides | test (rescan) |
| Model failure / unreachable server / malformed output | tests (fake provider + port 9) |
| Interrupted batches | test (cancel) + real-model cancel/resume |
| Works without AI | default provider "No AI"; all browsing paths are offline |
| Offline startup | by construction: no network code runs unless the user triggers discovery, test or classify. A run with the network disabled was **not** performed. |

## Unresolved / known limitations

1. **"All design fonts" can look sparse** before AI sorting, because most
   third-party typefaces have no PANOSE / OS/2 class and land in *Unclassified*.
   Resolved for the default view: the app now opens in *All fonts*.
2. Mixed-DPI multi-monitor behaviour was **not** tested (single display).
   Rendering uses `pixels_per_point`, so a monitor change re-renders at the
   new scale.
3. Bidi is a simplified per-script-run model, adequate for single specimen
   lines but not full UAX #9.
4. Colour emoji fonts in sbix format are not rendered in colour; fallback is
   their outline or bitmap glyphs.
5. Origin "System" relies on location + HKLM registration + a built-in list of
   known Windows families. Optional Windows Features-on-Demand fonts not on
   that list show as *Installed*.
6. Marlett shows some glyph-sample cells marked as missing (symbol-cmap code
   points that the shaper doesn't map). Honestly flagged, but not ideal.
7. (removed)
8. Variable-font axes beyond named instances (custom slider values) are not
   exposed.
9. AI results from earlier prompt versions stay cached and are shown; the new
   prompt (v4, tag-oriented) is used for fonts not yet sorted or re-sorted.
10. Installing a collection file installs every typeface inside it, even
    unmarked ones (Windows installs files, not individual typefaces). The
    confirmation dialog says so.
