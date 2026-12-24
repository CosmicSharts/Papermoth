# Papermoth: how it is built

For whoever works on this next. Papermoth is a PDF editor in the spirit of Acrobat 8 and 9: menus, small
square toolbars, panels that stay shut until opened. No account, no cloud, no adverts, nothing sent
anywhere. It runs on Mac, Windows and Linux, in a browser, and from the command line.

## The parts

| Folder | What it is |
|---|---|
| `core/` | The engine: reading, drawing, editing and writing PDF files. No window code, no system calls. |
| `app/` | The window (egui), shared by all platforms. `papermoth` is the program, `papermoth_app` the library. |
| `cli/` | `papermoth-cli`, the engine for scripts. |
| `vendor/hayro*` | The drawing engine by Laurenz Stampfl, with small changes marked `Papermoth:`. |
| `vendor/scan-*` | Scanning, page clean-up and reading words, from the program Simple Scan. Take a newer one in with `tools/take-scan-engine.sh`; `tools/scan-engine.patch` holds the few lines the browser needs. |
| `packaging/`, `tools/package.sh` | What goes around the program on each platform, and the script that builds it all. |
| `tools/licences.py` | Collects the licences of all libraries. Run it after changing them. |

## The engine

- **Edits lie over the file.** `Doc` holds the untouched file (`base`) and a map from object number to
  its new value (`edits`). A `Doc` is cheap to clone, so undo is a list of clones. `Doc::rev()` changes
  with every edit.
- **Saving** adds to the end of the file when it can (`can_append`), so signatures stay good and a
  small change to a huge file is written at once. After redaction or cleaning, `forget_file()` makes
  sure that every way of saving writes the file anew, without the old content.
- **Page content is patched, not rewritten**: `content.rs` reads a page into a `Scene` (letters, runs,
  items, each with the bytes it came from); `edit.rs` turns changes into replacements of byte ranges.
  What nobody touched stays as it was, byte for byte. Groups (form XObjects) are copied before a change.
- **Text editing** (`blocks.rs`): a paragraph is lifted out, edited and set again. Lines that were not
  touched never move.
- **Own fonts** (`fonts.rs`): the 14 standard fonts, and any font of the computer, embedded with only the
  letters used. Right-to-left writing is shaped and ordered here; egui cannot do that, so the window
  draws such words through the engine too (`app/src/words.rs`).
- **Fonts a file only names** (`fonts::resolve`, `vendor/hayro-font/src/named.rs`): the standard names stay
  with the built-in fonts, any other name is drawn with the computer's font of that name if there is one, and
  Chinese, Japanese and Korean ones with a fitting font of the same land. A letter that no font has is left
  empty, never drawn as another one. Drawing and reading must ask the same resolver (`render::settings`), as
  they share the memory of fonts.
- **Making documents** (`create.rs` reads Markdown, web pages, Word, tables and pictures; `flow.rs` sets
  them on pages): a paragraph runs the way its first strong letter says, and list numbers, side lines and
  columns of tables follow. `left` and `right` in such files are sides of the paper; `start` and `end`
  turn with the writing (`Para::sides`).
- **Drawing**: a `Painter` belongs to one thread and remembers fonts and parsed pages of up to six files.
  Unpacked pictures are kept once for all threads (`render::PICTURES`) and forgotten with the file.
  `par.rs` spreads work over half the processors. Dark pages are the finished picture with light and dark
  swapped; photos are swapped beforehand (`Paint::keep_photos`), so they come out as they are.
  Letters on the screen are drawn a little stronger than their outlines ask for (`Paint::weight`, a choice in
  the preferences), as fine strokes look pale on a screen; printing and exporting never do that.
- **Signing** (`sign.rs`, `cert.rs`, `der.rs`): own small ASN.1 code, all cryptography from the RustCrypto
  libraries. Seals are `adbe.pkcs7.detached` with SHA-256.
- **Scripts in files are never run.** `script_calc.rs` recognises the ready-made ones for sums, dates and
  number formats and does their work itself.
- **Unseen words** (`unseen.rs`): recognised text lies under the page in a font without shapes, tagged so
  that it can be taken away again.
- **Tables on a page** (`Walls` in `text.rs`): drawn lines part the cells, so that each is chosen and edited alone.
  `content.rs` therefore collects lines (`Scene::rules`) also when only the words of a page are wanted.
- **Headers and footers in conversions** (`running.rs`): lines that come again on page after page become those of the
  Word file, with page numbers as fields.
- **Large files**: named places are gathered once per document (`Doc::names`), fields stand in the order of their names
  (`Form::sorted`, `Form::under`), and searching goes on in small steps. Before adding a loop over all fields or pages
  inside another one, try it on a form with 4,000 fields.
- **Damaged files** can claim anything. Sizes, counts and lengths from a file are checked before memory is asked for;
  `core/examples/broken.rs` bends real files at random and watches for falls, long waits and too much memory.
- **Reading order** (`text.rs`): PDF pages hold letters in the order they are seen. `to_logical` puts lines
  with Arabic or Hebrew back into the order they are read, brackets and numbers included. The other way
  round, brackets drawn in such lines are recorded by their shape, as every other program does it.

Everything stands in the page space of the PDF (y up); `Doc::page_matrix` goes from there to the page as
people see it (y down).

## The window

- `App` = open documents (`tabs`) + `Shared` (settings, icons, painted tiles, what the user is doing) +
  the dialog in front. `App::frame` lays the window out by hand, in the order: results of the workers,
  keys, bars, pages, panels, dialogs, then the commands pressed (`run.rs`).
- **Everything the user can do is a `Cmd`** (`command.rs`): menus, buttons, keys, the search for tools and
  the Mac menu bar all come from that list. `state::can` says when it is possible, `state::is_on` when it
  is ticked.
- **Nothing slow happens in a frame.** Tiles, text and the search index come from worker threads
  (`service.rs`). Longer work is a `task`: called again and again until it answers `Some`, with a line and a
  Cancel button in the status bar. In a browser there are no threads and the same tasks run in slices.
- **Changing a document** always goes through `Tab::change(name, touch, f)`, which notes the undo step and
  says which pages have to be painted again.
- `act.rs` is what the mouse does on a page, tool by tool; `content_edit.rs`, `edit_box.rs`, `fields.rs`,
  `comments.rs`, `signing.rs`, `scan.rs`, `ocr.rs`, `print.rs`, `speak.rs` are what their names say.
- **Saving a file** (`files::write_doc`) writes a new file beside the old one, reads it back and only then
  puts it in its place, through links and with the rights and labels the old file had. One document is written
  once at a time: `Tab::saving` is on meanwhile, and what comes in that time waits in `Tab::after_save`.
- **Nobody sees the window** (covered, minimized, hidden): then no picture is made and only `App::behind` runs. What
  has to go on all the same belongs there: closing with its question about unsaved work, answers of threads,
  files from outside, the voice.
- **Files that others change** (`watch.rs`): a thread looks once a second at the file of the document in front.
  A new version is shown at once when nothing of one's own is in the way; otherwise a line above the pages says
  so, and saving asks first.
- **Words that people wrote** (names of files, comments, bookmarks) may be in any script: draw them with
  `Shared::piece`, `say_at` or `say_wrapped`, never with a plain label. Lists that drop down with such names
  are `kit::choose`, round buttons `kit::radio`, tips `kit::tip`; egui's own would put Arabic in the wrong order.
- **Two documents side by side** (`App::two`, `App::tie`): the right one is moved along with the left one
  through `View::place` and `View::go_along`, and the other way round. `Shared::pair` says which belong
  together, `Shared::passive` that the document being drawn is not the one in use.
- **Reading mode and the full screen**: everything but the page is left out, and `App::reading_bar` shows a few
  buttons at the foot while the mouse moves. On the full screen each tab shows one page at a time on black;
  `Tab::in_window` keeps how it stood before, and that is what is remembered for the file.
- **Keys move as in the old Acrobat** (`App::move_by_keys`): up and down scroll, Page Up and Down and the space
  bar go on by a window or, at Fit Page, by a page; arrows move what is chosen instead; the space bar held down
  lends the Hand tool. `consume_key` ignores extra Shift and Alt, so ask for the longer combination first.
- **Long lists** draw only the rows in sight, through `kit::rows`, which also takes care of the space between them.
- **Icons** are drawn from outlines for exactly the size in dots they are shown at (`Icons::paint`).
- **What is dragged** from file to file (pages from the thumbnails) ends up in `Shared::dropped`, which
  `run.rs` takes up, as it needs both documents at once.
- **Controls drawn by hand** (tabs, thumbnails, rows of lists) tell screen readers and the tests what they
  are with `kit::told`. In menus a command can stand under another name with `M::Named`.
- **Reading scans** (`ocr.rs`): the first time a program reads on a Mac, the system prepares its reader for a
  minute or two. `prepare` lets one ask for it while the others wait, and it is asked as soon as a scan is
  opened. Always read through `ocr::read`.
- After `allocate_exact_size`, draw inside the space with `ui.new_child`; `scope_builder` would set the next
  row back over it.
- **Dialogs** say how wide they are (`Dialog::width`). A row that is wider pushes everything below it
  wider too; the test `all_commands…` fails when a dialog is not as wide as it says, is higher than 700
  points, or has a field without a spoken name (`accessible_name`, `labelled_by`, or inside `kit::row`).
- Settings lie in `platform::home()`: `settings.json`, one small file per dialog, `Backups/` (originals of
  files changed for the first time), `Recovery/` (unsaved work, every 45 seconds). Each file
  there begins with the name of the run that wrote it; `<run>.run` stays locked while that run
  lives, so a second window never offers work that is still open in the first. Of files over 20 MB only
  the changes are kept, with a sign of the file they belong to. Nothing kept is deleted before it is open again.

### Two looks

`prefs.modern` chooses between them; nothing but the drawing differs, and both use the same commands. The classic
look is in `bars.rs`. The modern one is in `modern.rs`: tabs with Home and Tools, one toolbar, a bar for the group
of tools in use (`Shared.group`), the list or rail at the right and the Format panel. `Look.flat` tells the shared
controls in `kit.rs` to draw without shading, and `icons.rs` draws the same icons as lines in one color.

Edit (`Shared.edit_all`) takes words and pictures with one tool. It opens the group Edit PDF, and Close leaves both.
The frame round words is in `edit_box.rs` (`frame`, `draw_frame`), for paragraphs of the page and for text boxes.
`Block::set_box` breaks the lines anew. A paragraph that was pulled or moved is written at the end of the page, so that
no picture covers it and no clip cuts it off. A PDF has no boxes: room below the words is not kept after closing.

### Starting and closing

`graphics.rs` chooses the graphics system on Windows and tries a second one if the first fails. A file that is
opened while the window is closing starts the program again (`launch.rs`), so that it is not lost.

## Building

```
cargo run --release -p papermoth                 # the program
cargo test --workspace                      # tests; no window appears, nothing is printed or heard
tools/package.sh <folder> mac windows linux web
```

Windows and Linux are built from a Mac with zig and `cargo-zigbuild`.

### Looking at the window without a window

`app/examples/shot.rs` runs the real window code off screen and saves pictures:

```
PAPERMOTH_HOME=/tmp/r cargo run --profile fast -p papermoth --example shot -- size=1280x860 scale=2 \
  open=file.pdf cmd=FitPage click=400,300 state shot=out.png
```

Its steps are listed at the top of the file. The program itself also listens to
`PAPERMOTH_HOME` (another folder for settings), `PAPERMOTH_HIDDEN=1` (never show the window),
`PAPERMOTH_REPORT=file` (write down four times a second what the window shows, and how soon the first page stood there) and `PAPERMOTH_QUIET=1` (read aloud
without sound).

The Mac's text reader keeps what it prepared under the name of the program. Test programs get a new name with
every build, so run them under one that stays (`CARGO_TARGET_AARCH64_APPLE_DARWIN_RUNNER` set to a script that
links them to a fixed name), or the reading tests take minutes.

`app/tests/drive/mod.rs` is the hand that presses the keys, for that example and for the tests in
`app/tests/`: `window.rs` runs every command with nothing chosen, with words chosen and with a comment
chosen, and opens every dialog; `work.rs` does whole jobs from beginning to end (black out, lock, sign,
combine, print, compare and so on) and reads the files that come out; `scan.rs` scans a pile of paper with a
pretend scanner, over the network of this computer only. While `platform::pretend` is on, no file dialog opens
and nothing leaves the program: clipboard, mail and Finder are only noted down, and the only printer is a
pretend one, whose sheets end up in `pretend::PRINTED`.

`app/examples/monkey.rs` presses, types and drags at random and tells which steps led to a fall.

## Rules worth keeping

- The look: Acrobat 9, drawn from scratch. Never use Adobe's icons, names or files. Squared shapes.
- Panels, offers and tips never open by themselves.
- A tool is used once after a click, until Escape after a double click; the button shows which.
- Say plainly what cannot be done (XFA forms, scripts), and never pretend that something worked.
- Every message is one or two sentences that anyone understands.
