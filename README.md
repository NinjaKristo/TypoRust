<p align="center">
  <img src="assets/icon.png" width="160" alt="TypoRust icon">
</p>

<h1 align="center">TypoRust</h1>

<h3 align="center">A fast, offline font browser for Windows: the fonts are the interface.</h3>

<p align="center">
  Font browser for Windows 10 and 11. Every font you have, installed, in a folder or inside a .zip, drawn in its own typeface.
  Your own preview text, a glyph viewer, categories, batch install, custom colours and themes, and optional local AI tagging.
  One <a href="https://github.com/NinjaKristo/TypoRust/releases/latest/download/TypoRust.exe">single exe</a>: no installer, no account, no internet.
</p>

<p align="center">
  <img src="https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-555" alt="platform: Windows 10 | 11">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-0a7bbb" alt="license: MIT"></a>
  <a href="https://github.com/NinjaKristo/TypoRust/releases/latest"><img src="https://img.shields.io/github/v/release/NinjaKristo/TypoRust?label=release" alt="latest release"></a>
</p>

<p align="center">
  <a href="https://github.com/NinjaKristo/TypoRust/releases/latest/download/TypoRust.exe"><b>Download TypoRust.exe</b></a> ·
  <a href="https://github.com/NinjaKristo/TypoRust/releases">Releases</a> ·
  <a href="#highlights">Features</a> ·
  <a href="#use">How to use</a> ·
  <a href="#build">Build</a>
</p>

<p align="center">
  <a href="docs/screenshots/1-cards-light.png"><img src="docs/screenshots/1-cards-light.png" width="860" alt="Cards view, light theme, custom text"></a><br>
  <sub>Cards · light · custom text</sub>
</p>

<table align="center">
  <tr>
    <td align="center"><a href="docs/screenshots/2-list-light.png"><img src="docs/screenshots/2-list-light.png" width="420" alt="List view, all fonts"></a><br><sub>List · all fonts</sub></td>
    <td align="center"><a href="docs/screenshots/3-categories.png"><img src="docs/screenshots/3-categories.png" width="420" alt="Categories view"></a><br><sub>Categories</sub></td>
  </tr>
  <tr>
    <td align="center"><a href="docs/screenshots/4-cards-dark.png"><img src="docs/screenshots/4-cards-dark.png" width="420" alt="Cards view, dark theme"></a><br><sub>Cards · dark</sub></td>
    <td align="center"><a href="docs/screenshots/5-settings.png"><img src="docs/screenshots/5-settings.png" width="420" alt="Settings with colour wheel"></a><br><sub>Settings · colour wheel</sub></td>
  </tr>
</table>

## Highlights

- **Three views:** Cards - List - Categories
  Switch with shortcuts.  customize size and # of columns easily.
- **Real specimens:** every typeface is drawn with its own font file; type
  your own preview text, and missing characters are outlined in red.
- **View/Install fonts in a folder or .zip**  in a temp view mode
- **Batch Install** select singly, whole font family, or shift click grouping, won't lose your selections.
- **Glyph viewer** every glyph a typeface really draws (English first, other languages on request): right-click → Glyphs…, Alt+click or Ctrl+G
- **Preview texts** fox/dog pangram, Lorem ipsum, "Sphinx of black quartz…", AaBbCcDdEeFf / 0123456789 on two lines, plus your own; right-click the preview box. An empty box uses the default.
- **Auto** button next to px picks columns and size together: as many columns as fit the preview text for 9 in 10 fonts at a size that suits the window width (Undo / Ctrl+Z goes back); **#** adds 0123456789 to the preview text
- **Multi-line preview** up to 6 lines (Enter); the box shows 2 and scrolls
- **Reset to last view / default view** right-click any empty space or the preview box (also under Settings → Preview texts). Default view = system theme, gray page with white cards, 3 columns, 28 px, font names hidden; Reset to last view undoes it
- **Right-click to a setting** right-click a card, the page, the toolbar or a font name and pick its setting (e.g. *Card background colour…*); Settings opens there with it outlined
- **Name contrast** font names and card family names (both default 10%) each have a contrast slider (Settings → Display)
- **Glow fixes** a DirectX drawing option and a Monitor halo fix slider (Settings → Display) for PCs where the driver or monitor adds a glow around letters; see *If letters show a glow or fringe*. The halo fix is a slider (Settings → Display) that adds a faint ring around letters to cancel the light or dark fringe some monitors' sharpening adds
- **Custom Shortcuts** customize in settings
- **Custom colors**
- **System (default) / Light / Dark themes**
- **Search** by font family, typeface, file name, category, or tag;
- **local AI** sorting. optional, vision model tags and categorizes.
- **Private and offline:** no telemetry, no network, no account. Read-only
  except the install you confirm.
- **Portable**: [single exe](https://github.com/NinjaKristo/TypoRust/releases/latest/download/TypoRust.exe), no installer. Put it anywhere and run it.

## Details

- Renders every typeface **with its own font file**. Browsing never installs
  or registers anything.
- Characters a typeface lacks are outlined in red.
- Symbol and non-Latin typefaces show a sample of
  glyphs they actually contain, labelled "glyph sample".
- Indexes installed fonts (Windows and per-user) plus any folders you add,
  recursively. Supports TTF, OTF, TTC and OTC, including every typeface in a
  collection file and the named styles of variable fonts. Legacy `.fon` and
  other unsupported formats are listed as such in Settings.
- Read-only by default: no uninstall, move, delete or modification of fonts.
  The single exception is **Install marked fonts** in a temporary view, which
  you start and confirm yourself (see below).
- No telemetry, no network access during normal use, no account, no trial, no payment.

## Use

| Action                                                        | How                                                                                                                                                |
| ------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------- |
| Switch view                                                   | top right eye button, or Shift+1 / Shift+2 / Shift+3 (Settings → Keyboard shortcuts)                                                              |
| Search font family, typeface name, file name, category or tag | Type in**Search** (Ctrl+F)                                                                                                                   |
| Change the preview text                                       | Type in the preview box (applies live). Right-click it for the built-in texts and your own (Settings → Display → Preview texts); empty = default |
| Category view                                                 | Category drop-down (default 5 fonts shown, change in settings).After selection, backspace goes back to last category                               |
| Density                                                       | Columns  and the px size control.- + smaller size Shift(- +) # of columns                                                                          |
| Hide / show the font names                                    | Eye button (top right)*or*Ctrl+Shift+\                                                                                                           |
| Navigate                                                      | Arrow keys, PageUp/PageDown, Home/End; Enter opens details; Ctrl+C copies the name                                                                 |
| Glyphs of a typeface                                          | Right-click →*Glyphs…*, Alt+click a specimen, or Ctrl+G. English glyphs first; *Other languages detected* shows the rest                     |
| Undo a view change                                            | Right-click empty space →*Reset to last view* (or *Reset to default view*)                                                                    |
| Details, reveal file, copy name, assign category              | Right-click a specimen (double-click opens details)                                                                                                |
| Look at a folder or .zip without adding it                    | `...` → *Temp view of folder/zip* → Folder… / Zip file…  or drag it onto the window, or `TypoRust.exe `                                  |
|                                                               |                                                                                                                                                    |

Settings and the index are kept in `%LOCALAPPDATA%\TypoRust`. If a file named
`portable` sits next to `TypoRust.exe`, they are kept in `TypoRust-data\`
beside it instead. `TYPORUST_DATA` overrides both.

## Views

- **Cards** (default, Shift+1): one card per font family listing all its
  typefaces. Cards are placed left to right into the shortest column
  (bricklayer), so lower cards move up and there are no gaps. A family taller
  than the window continues in a "(continued)" card in the next column.
  Everything re-flows when the window, size or column count changes, keeping
  the family at the top in view. Up/Down move within a family, Left/Right
  jump to the previous/next family.
- **List** (Shift+2): the dense specimen grid.
- **Categories** (Shift+3): one equal-size card per category with 5 sample
  typefaces from different families (Settings → Display). **See other N →**
  opens the whole category as cards; **Backspace** (or *← Categories*) returns
  to the overview at the same scroll position.

## Colors (settings)

* **Colors and cards**

  * card line width (0 = no line)
  * stroke thickness
  * toolbar
  * background
* Eye Dropper (click anywhere on the screen, including other windows; Esc cancels)

  * color wheel
  * brightness
  * slider
  * hex field
* Light and dark themes keep separate colors.

  * Defaults: light theme = light gray page (#F6F6F6) with white cards
  * Dark theme = dark gray page (#303030) with black cards, no card line.
    *Default colours* returns to these.
    *Black page, white cards, no line* sets a high-contrast look (reversed in the dark theme). Di and name colors adapt automatically to the
    background.

## Font sources

Your library is the installed fonts (Windows and per-user, can be switched
off) plus every folder you add in Settings → Font sources. Folders are
searched recursively and only read.

A temporary view shows only the fonts in one folder or .zip, without adding
them to your library. Zips are read in memory; nothing is extracted. Fonts
already installed on this PC are labelled "already installed".

## Temporary view and installing

The bar under the toolbar shows the full path of the folder or zip followed by
"*A* families / *B* files" (hover it for the typeface count). **Mark for install** is on by default: a
click marks or unmarks that typeface (highlighted), **Shift+click** marks
everything between the last click and this one, clicking a family's name at
the top of its card marks all its typefaces (click again to unmark them), and Space toggles the selected
one. **Ctrl+Z / Ctrl+Y** (or Ctrl+Shift+Z) undo and redo marking. Marks are
saved per folder/zip and survive view changes and restarts; if the app is
closed with a temporary view open, it reopens it at the next start.

Fonts that put the style into the family name (for example "4114 Blaster
Italic" and "4114 Blaster Condensed") are grouped under one card by name
("4114 Blaster"), in the library as well as in temporary views.

**Install N marked…**
lists the files and asks before doing anything. Installation is per-user (no
administrator rights): files are copied to
`%LOCALAPPDATA%\Microsoft\Windows\Fonts` and registered under
`HKCU\…\Fonts`, exactly like Windows' own "Install". Originals are never
changed. Uninstall through Windows Settings → Personalization → Fonts.

## Categories

Origin and appearance are separate. **Origin** (Windows system / installed /
external folder / unknown) comes from location, registry registration and a
list of known Windows families. A font is never called a system font just
because it is installed. **Appearance** comes from, in order of precedence:

1. your manual assignment (always wins, survives rescans);
2. deterministic metadata for symbols/icons (cmap + declared PANOSE/OS/2
   class), non-Latin typefaces (Unicode script coverage) and monospace (fixed
   pitch). AI never overrides these;
3. an optional local vision model's answer, applied automatically only when
   "Apply AI results automatically" is on and the model is at least the set
   percentage sure (default 75%); otherwise it stays a suggestion you can
   Accept or Reject;
4. PANOSE / OS/2 family class rules;
5. otherwise *Unclassified*.

Categories are deliberately broad (Serif, Sans Serif, Monospace, Script &
Handwritten, Display & Decorative, Symbols, Non-Latin). Finer distinctions
are **tags** (slab, rounded, geometric, humanist, condensed, high contrast,
blackletter, handwritten, …) from metadata and the AI model. Tags are
searchable and appear as views at the bottom of the category menu.
Categories can be renamed, created, merged and included in or excluded from
*All design fonts*; changes are saved immediately.

## Optional local classification

Settings → *Automatic sorting with a local AI model*. The section contains a
step-by-step guide:

1. Choose Ollama (`127.0.0.1:11434`), LM Studio (`127.0.0.1:1234`) or an
   explicitly configured OpenAI-compatible endpoint, then **Discover models**
   (only image-capable models are listed).
2. **Test with one font** sends Georgia and shows the answer and what would
   happen with it. Nothing is saved.
3. **Try on 12 unclassified fonts** runs a small batch; the results table
   shows each font's sample, where it goes, its tags, and whether the result
   was applied or kept as a suggestion.
4. **Sort all N unclassified fonts** runs in the background (pause, resume,
   cancel; an interrupted run continues where it stopped).
5. Review: **Accept** makes a suggestion your permanent manual choice,
   **Reject** discards it. **Clear AI results…** deletes all AI answers.

Every button has a tooltip saying what it does and how permanent it is.
AI results live only in TypoRust's index; font files are never changed.

The models measured on this machine are useful but imperfect, and their
self-reported confidence is not calibrated (see PROGRESS.md). Treat AI
results as suggestions, review them, and use manual assignment where it
matters.

## If letters show a glow or fringe

On some PCs, letters (thin fonts especially) show a light glow on coloured cards, or a dark rim on dark cards, that other programs don't show. TypoRust draws exact pixels (a screenshot shows no glow), so the glow is added afterwards, either by the graphics driver or the monitor. Try these in order:

1. **Settings → Display → Drawing → DirectX**, then restart TypoRust. By default TypoRust draws with OpenGL, and some graphics drivers apply game effects (sharpening, FXAA, filters, RTX HDR or Digital Vibrance) to OpenGL programs. DirectX avoids that.
2. **Graphics driver settings for TypoRust.exe.** NVIDIA Control Panel → Manage 3D settings → Program settings → add TypoRust.exe: set Image Scaling / Image Sharpening and FXAA to Off and Antialiasing to "Application-controlled". In the NVIDIA app, turn off filters, RTX HDR and RTX Dynamic Vibrance for it. AMD: turn off Radeon Image Sharpening for it.
3. **Monitor sharpness.** If the glow also shows in other programs, lower the monitor's Sharpness (often 0 or 50 is neutral) or turn off "super resolution", "clarity" or similar modes.
4. **Settings → Display → Monitor halo fix.** If none of the above helps, raise this slider until the glow disappears. It adds a faint ring around the letters that cancels it out.

## Build

Most people don't need to build anything: [download TypoRust.exe](https://github.com/NinjaKristo/TypoRust/releases/latest/download/TypoRust.exe) and run it.
To build it yourself, pick whichever is easiest:

**1. One command (Rust installed).** Builds and installs `TypoRust.exe` into `%USERPROFILE%\.cargo\bin`:

```powershell
cargo install --git https://github.com/NinjaKristo/TypoRust --locked
```

**2. From a clone.**

```powershell
git clone https://github.com/NinjaKristo/TypoRust.git
cd TypoRust
cargo build --release          # target\release\TypoRust.exe
```

You need Windows 10/11 x64, [Rust](https://rustup.rs) (stable, MSVC toolchain) and the
Visual Studio C++ build tools (for the bundled SQLite). Nothing else.

**3. Ask your coding agent.** No Rust setup? Point any coding agent at this repo and say
*"build TypoRust.exe for me"*. It's a plain `cargo build --release`, so it will find its way.

More detail, tests, packaging and the release checklist are in [BUILD.md](BUILD.md).
License: MIT ([LICENSE](LICENSE)); dependencies in [THIRD_PARTY.md](THIRD_PARTY.md).
