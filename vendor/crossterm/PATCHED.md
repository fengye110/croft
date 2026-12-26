# crossterm 0.29.0, patched for croft

This is the crates.io release of [crossterm](https://github.com/crossterm-rs/crossterm)
0.29.0, MIT, with five changes. croft builds it from here through
[patch.crates-io] in its own `Cargo.toml`.

Its `Cargo.toml`, `src/`, `examples/`, `README.md` and `LICENSE` are copied from
the published crate.

## The change: `CSI 1;<modifier> R` reaches the app as a modified F3

Terminals encode Shift+F3 (and the other modified F3 chords) as
`CSI 1;<modifier> R` — both the legacy xterm encoding and the kitty keyboard
protocol's `CSI 1; modifier R` form — and some send the kitty `CSI 57366;2 u`
form instead. Published crossterm routed every `CSI ... R` to
`parse_csi_cursor_position`, so the event reader filtered it out as an internal
cursor position report and the key vanished before `read()` returned it. The
kitty functional-key table also omitted F1–F12 (57364–57375), leaving them as
unmapped Private Use Area characters.

Now:

- `parse_csi` treats `CSI 1;<modifier>[:<kind>] R` with a real modifier value
  (2..=255) as `KeyCode::F(3)` plus those modifiers, and everything else
  ending in `R` as a cursor position report. The two encodings are inherently
  ambiguous when a real report is for row 1, column 2..=255; croft never asks
  for the cursor position inside its event loop, so the key reading wins.
- `translate_functional_key_code` maps kitty codepoints 57364..=57375 to
  `KeyCode::F(1)..=F(12)`.

## The second change: Meta ESC prefixes reach the app as Alt+key

Many terminals encode Alt+F1–F4 as a Meta ESC prefix followed by the SS3
function-key sequence, so Alt+F3 arrives as `ESC ESC O R` (and Alt plus a CSI
key as `ESC ESC [ ...`). Published crossterm split the two leading ESCs into
an Esc key and let the SS3 tail (`O`, `R`) fall through as typed characters,
which could insert literal `R`s into the editor. `parse_event` now treats a
second ESC before `O` or `[` as the ALT modifier on the sequence that follows,
and waits for the third byte when the buffer is only `ESC ESC` and more input
is available; a complete double-Esc alone still parses as Esc. The byte-fed
`Parser::advance` in both unix sources splits `ESC ESC <other key>` into Esc
plus that key, so the lookahead never swallows the key that follows.

A read boundary can split the Meta sequence itself: the first read ends at
`ESC ESC` with `more=false`, and `O R` arrives in the next read. The parser
now holds that pair for the next read (completing Alt+F3) or for a 50 ms
timeout, after which it falls back to one Esc. Both event sources include the
pending deadline in their poll timeout, so a normal split read does not lose
the prefix and an idle double-Esc still resolves promptly.

## The third change: `CSI 31~` reaches the app as Shift+F7

Some terminals/SSH clients encode Shift+F7 as the unmodified `CSI 31~`
(user-reported `cat -v` output `^[[31~`). Published crossterm's special-key
table decodes `CSI 26~`, `CSI 29~` and `CSI 31~` all as bare F14, so Shift+F7
was indistinguishable from F14. `parse_csi_special_key_code` now maps the exact
unparameterized `CSI 31~` to `KeyCode::F(7)` + `KeyModifiers::SHIFT`; `CSI 26~`
and `CSI 29~` (and any parameterized `CSI 31;...~`) still decode as F14, so
Shift+F2/Shift+F5 encodings and modified F14 are not misread as Shift+F7.

## The fourth change: XTWINOPS cell-size reports reach the app

A sixel terminal that reports no TIOCGWINSZ pixel geometry is asked for its
cell pixel size with `CSI 16 t` (with `CSI 14 t` + `CSI 18 t` as the fallback
pair) on startup and after each SIGWINCH. The replies (`CSI 6 ; height ;
width t`, `CSI 4 ; height ; width t`, `CSI 8 ; rows ; cols t`) arrive on stdin
where published crossterm treated them as unparseable key input and dropped
them without telling the app. The parser now records them in a process-wide
slot exposed by `event::take_cell_pixel_report() -> Option<(width, height)>`
(combining 14 t + 18 t when 16 t is absent) and still swallows the sequence
without emitting an event, so the report never reaches the key handler. The
app polls the slot and re-bakes fixed-pixel sixel icons after a font zoom.
A direct 16 t cell size is tracked separately from the 14 t + 18 t fallback
pair, which publishes a cell only after both halves of the same round arrived;
a split read or a later round therefore never derives a cell from a new pixel
size and the previous cols/rows.

Because such a reply produces no input event, the mio event source must not
loop straight into another read on the blocking tty fd: that used to freeze the
UI in `event::poll(Duration::ZERO)` until the next keypress. After consuming a
read that produced no event it now returns to the mio poll loop, so the caller's
timeout and pending ESC ESC deadline are honoured (a zero timeout returns
promptly). It also reports tty EOF and non-`WouldBlock` read errors instead of
spinning on a closed descriptor.

## The fifth change: xterm modifyOtherKeys sequences reach the app

Terminals using xterm's `modifyOtherKeys=2` mode encode a modified key as
`CSI 27;<modifier>;<keycode>~` (for example Alt+Enter as `CSI 27;3;13~` and
Ctrl+Enter as `CSI 27;5;13~`). Published crossterm's `~`-terminated table only
understands the fixed special-key numbers (`CSI 3~`, `CSI 1;2~`, ...), so
these sequences failed parsing and were dropped before reaching the app.
`parse_csi_special_key_code` now decodes `27;<modifier>;<key>~` for Enter,
Tab, Esc, Backspace and printable ASCII (`27;<modifier>;<codepoint>~`, for
example Ctrl+Alt+G as `27;7;103~`), keeping the modifier bits and lock state,
so modified Enter and modified letter chords are delivered as the
corresponding key events.

`cargo test --manifest-path vendor/crossterm/Cargo.toml --lib` runs the
patch's tests among the crate's own.

Drop this copy and the `[patch.crates-io]` entry once upstream crossterm parses
modified F3, `CSI 31~` as Shift+F7, the kitty F1–F12 functional codes, Meta-prefixed SS3/CSI
Alt keys, xterm `modifyOtherKeys` sequences, and exposes XTWINOPS cell-size reports.
