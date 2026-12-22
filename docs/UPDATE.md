# Updating croft

`croft update` explicitly checks a complete croft ELF at a fixed HTTP URL and
atomically replaces the running executable when the remote build is newer.
The same Range check also runs once automatically five minutes after a local
croft starts, and can be run at any time from the Settings gear's **Update**
menu item or the Command Palette's **Update** command. The remote update
cards are centered on the screen. When the remote build is strictly newer, a
popup shows the remote
version and its compile time in Beijing time (`YYYY-MM-DD HH:MM:SS
(+08:00)`) with **Update** and **Ignore** buttons. Update downloads and
replaces the binary in the background (showing percentage progress) and
relaunches croft; Ignore dismisses the popup. After Update is clicked the popup stays open showing the update
status (`Updating croft` with download percentage and bytes, or `Update
Failed` with the reason and Retry / Ignore); the status bar's update pill also
shows the progress, and clicking Ignore during the download closes the card
while the status bar keeps tracking the update. A manual check that finds no
newer build opens a **No Update** card showing the current version and Beijing
build time with the message `croft is already the latest version.`, and the
status bar also says `No update: croft vX is the latest version`. A failed
manual check opens an **Update Check Failed** card with the reason; both
cards close with Ignore. `CROFT_NO_UPDATE_CHECK` disables the automatic check
and refuses manual checks. `CROFT_UPDATE_CHECK_DELAY_SECS` overrides the
five-minute delay for diagnostics; normal use leaves it unset. The daily
GitHub Release update mechanism is separate.

```bash
croft update                              # check, then download and replace if newer
croft update --check                      # print local/remote build times; download nothing
croft update --force                      # replace even if the remote build is not newer
croft update --url http://host/tools/croft
CROFT_UPDATE_URL=http://host/tools/croft croft update
```

URL precedence is `--url` > `CROFT_UPDATE_URL` > the default
`http://192.168.91.75:8080/tools/croft`. The URL must name the complete ELF
file (not a directory). Only `http` and `https` URLs are accepted.

## Embedded build time: the `.croft.build` section

`build.rs` generates a fixed-layout payload and `src/build_meta/format.rs` is
the single encoder/decoder shared by the build script and the runtime. On
Linux and Android the payload is linked as a read-only ELF section named
`.croft.build` via `#[used]` plus `#[unsafe(link_section = ".croft.build")]`.
That keeps the bytes in the binary through LTO, `--gc-sections` and
`strip = true`. On non-ELF platforms the same bytes remain an ordinary static.

The section payload is 168 bytes, little-endian:

| Offset | Size | Field |
| --- | --- | --- |
| 0 | 8 | magic `CROFTMET` |
| 8 | 4 | format version (`u32`), currently `1` |
| 12 | 8 | build time as Unix seconds (`u64`) |
| 20 | 20 | UTC text `YYYY-MM-DDTHH:MM:SSZ` |
| 40 | 48 | short git hash, NUL-padded ASCII (`unknown` or `<hash>-dirty`) |
| 88 | 48 | full git hash, NUL-padded ASCII |
| 136 | 32 | crate version, NUL-padded ASCII |
| 168 | — | end of fixed prefix |

The decoder validates the magic, version, exact UTC form, agreement between
the Unix timestamp and UTC text, and NUL-padded hash/version fields. A legacy
136-byte section (before the version field existed) still decodes with
version `unknown`; extra trailing bytes are ignored so old readers accept a
newer section and a future compatible writer may pad the section. The
`.croft.build` section must be `SHT_PROGBITS`, at least 136 bytes and no more
than 4096 bytes.

`croft --build-info` and `croft update`'s local side both parse the bytes
embedded in the running binary; they do not trust a version string or file
mtime. Verify the section survives a build with:

```bash
readelf -SW target/debug/croft | grep .croft.build
readelf -SW target/release/croft | grep .croft.build
```

## Range-only check protocol

The check phase reads only four small regions and never downloads the whole
ELF. It never looks at `Last-Modified` or any upload timestamp.

1. `GET` with `Range: bytes=0-63` reads the ELF64 header. The response must be
   `206 Partial Content` and carry `Content-Range: bytes 0-63/<total>`.
   A `200` response means the server ignored Range: croft rejects it
   immediately without reading the body. Other statuses (including 404) and
   transport failures are reported.
2. `Range` reads the section header table named by `e_shoff`,
   `e_shnum`, `e_shentsize` from the first response's total size.
3. `Range` reads `.shstrtab` via `e_shstrndx` and locates `.croft.build`.
4. `Range` reads the `.croft.build` payload and decodes the build time.

Every response is checked for `206`, a matching `Content-Range` interval and
an unchanged total file size across the requests. The parser requires ELF64
little-endian (`ET_EXEC` or `ET_DYN`) with an `e_machine` matching this croft
build, rejects extended section numbering, and bounds all offsets and sizes:
`e_shnum <= 4096`, section header table `<= 1 MiB`, `.shstrtab <= 1 MiB`, and
`.croft.build <= 4096` bytes.

If any of the following happens, the remote is treated as unavailable: the
local file is not changed, the reason is printed, and `croft update` exits
normally with status 0. A URL that does not parse as an `http(s)` URL is a
fatal usage error instead (status 1).

- connection/DNS/TLS/timeout failure or non-206 HTTP status;
- server ignores Range or returns a malformed/mismatched `Content-Range`;
- the file is not an ELF64 little-endian binary for this architecture;
- the section header table or `.shstrtab` is missing/out of bounds;
- `.croft.build` is missing, malformed or of an unsupported format version.

## Comparison and update decision

The comparison field is the Unix timestamp in `.croft.build`. Only a remote
timestamp strictly greater than the local running binary's timestamp means an
update is available; equal or older means no update. The UTC text is validated
for format/consistency; `croft update` and the startup popup print build times
in Beijing time (`YYYY-MM-DD HH:MM:SS (+08:00)`).

- `--check` prints both build times and whether an update is available, with
  no full download and no file replacement.
- `--force` skips the "strictly newer" comparison and replaces with any valid
  remote binary; it never bypasses the remote-unavailable checks above.
- `--check` and `--force` conflict and are rejected together.

## Download and atomic replacement

When an update is needed (or `--force` is set), `croft update` does one plain
`GET` of the same URL and streams it to a temporary file in the target
executable's directory, printing a percentage and byte progress line while it
downloads:

- The target is the real path of `current_exe()` after `canonicalize()`, so a
  symlink on `PATH` stays in place and the real file is replaced. There is no
  backup.
- The temp name is `.croft-update-<pid>-<nanos>` in that same directory and
  is opened exclusively with `create_new` and mode `0755`. A pre-planted file
  or symlink at the name is refused, never followed.
- The downloaded size must equal the total from the Range check, so a changed
  file is detected. The temp file is then re-parsed from disk; its
  `.croft.build` must be valid and, unless `--force` was given, still strictly
  newer than the local build. If the remote changed to an equal/older build,
  the temp file is deleted, the target is untouched, and the command exits 0
  with a "remote binary changed while downloading" message.
- On success the temp file is `fsync`ed and renamed atomically over the
  target. The running process keeps using its old mapped binary; the command
  prints "re-run croft to use the new build".
- On any download, validation, write or rename error, the temp file is
  removed and the original executable is unchanged. A directory without write
  permission produces an explicit error naming the directory; `croft update`
  never retries with `sudo`.

## Exit behaviour

Normal exit (`0`): update available/checked, up-to-date, updated, remote
unavailable during the check phase, remote changed during download, or running
on a non-ELF platform (Linux/Android are the only platforms where replacement
is supported; elsewhere the command prints that and does nothing).

Fatal error (`1`): invalid URL, download failure, invalid downloaded file,
write/rename failure, or inability to resolve the running executable. Usage
errors from argument parsing exit `2`.

The popup's Update button runs the same replacement flow off the UI thread,
reports download progress in the status bar, and relaunches croft once the
binary has been replaced. The automatic check runs once per process, five
minutes after startup, and never runs when `CROFT_NO_UPDATE_CHECK` is set or
when croft was launched by a remote host; the Settings gear **Update** menu
item runs the same check immediately and reports both newer and up-to-date
answers. `croft update` remains separate from `update_check.rs`'s GitHub
Release popup.
