#!/usr/bin/env bash
# Build croft's Linux release binary as a static musl executable.
#
# Release builds always use plain Cargo and the `release` profile so the
# upstream SIMD and raw-syscall fast paths stay enabled.
#
# Usage:
#   ./release.sh [--target <triple>] [--output <path>]
#
# Defaults to x86_64-unknown-linux-musl and writes
# target/<triple>/release/croft. When cargo-zigbuild and zig are installed it
# uses the same cross toolchain as CI; otherwise it builds the x86_64 musl
# target with a musl-gcc wrapper from musl-tools.
set -euo pipefail

ORIG_PWD="$PWD"
REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$REPO_ROOT"

TARGET="x86_64-unknown-linux-musl"
OUTPUT=""
while [ $# -gt 0 ]; do
  case "$1" in
    --target)
      [ $# -ge 2 ] || { echo "error: --target requires a value" >&2; exit 2; }
      TARGET="$2"
      shift 2
      ;;
    --output|-o)
      [ $# -ge 2 ] || { echo "error: $1 requires a value" >&2; exit 2; }
      OUTPUT="$2"
      shift 2
      ;;
    -h|--help)
      sed -n '2,13p' "${BASH_SOURCE[0]}"
      exit 0
      ;;
    *)
      echo "error: unknown argument: $1" >&2
      exit 2
      ;;
  esac
done

case "$TARGET" in
  x86_64-unknown-linux-musl|aarch64-unknown-linux-musl) ;;
  *)
    echo "error: expected a Linux musl target, got: $TARGET" >&2
    exit 2
    ;;
esac

# Never let a caller's rustc wrapper redirect this release build.
unset RUSTC_WRAPPER RUSTC_WORKSPACE_WRAPPER CARGO_BUILD_RUSTC_WRAPPER

# The pinned toolchain in rust-toolchain.toml must have the target stdlib.
if command -v rustup >/dev/null 2>&1; then
  if ! rustup target list --installed 2>/dev/null | grep -qx "$TARGET"; then
    echo "==> adding Rust target $TARGET to the pinned toolchain"
    rustup target add "$TARGET"
  fi
fi

target_underscored="${TARGET//-/_}"
cc_var="CC_${target_underscored}"
ar_var="AR_${target_underscored}"

zig_available() {
  command -v zig >/dev/null 2>&1 \
    || python3 -c 'import ziglang' >/dev/null 2>&1
}

if command -v cargo-zigbuild >/dev/null 2>&1 && zig_available; then
  echo "==> cargo zigbuild --profile release --locked --bin croft --target $TARGET"
  cargo zigbuild --profile release --locked --bin croft --target "$TARGET"
else
  if [ "$TARGET" != "x86_64-unknown-linux-musl" ]; then
    echo "error: $TARGET needs cargo-zigbuild + zig (same as CI)" >&2
    echo "hint: python3 -m pip install ziglang && cargo install cargo-zigbuild --locked" >&2
    exit 1
  fi
  if [ -z "${!cc_var:-}" ]; then
    if ! command -v musl-gcc >/dev/null 2>&1; then
      echo "error: need cargo-zigbuild + zig, or musl-gcc (musl-tools) to build $TARGET" >&2
      echo "hint: python3 -m pip install ziglang && cargo install cargo-zigbuild --locked" >&2
      exit 1
    fi
    # Debian/Ubuntu's musl-gcc does not search the kernel UAPI headers under
    # /usr/include/linux or /usr/include/x86_64-linux-gnu. Put them after the
    # musl headers so `<linux/futex.h>` (src/cold_pager.c) resolves.
    wrapper="$REPO_ROOT/target/musl-gcc-wrapper.sh"
    mkdir -p "$(dirname "$wrapper")"
    cat > "$wrapper" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
args=()
for d in /usr/include /usr/include/x86_64-linux-gnu; do
  if [ -d "$d" ]; then
    args+=(-idirafter "$d")
  fi
done
exec musl-gcc "${args[@]}" "$@"
EOF
    chmod +x "$wrapper"
    export "$cc_var=$wrapper"
  fi
  if [ -z "${!ar_var:-}" ] && command -v ar >/dev/null 2>&1; then
    export "$ar_var=ar"
  fi
  echo "==> cargo build --profile release --locked --bin croft --target $TARGET"
  cargo build --profile release --locked --bin croft --target "$TARGET"
fi

BIN="$REPO_ROOT/target/$TARGET/release/croft"
[ -x "$BIN" ] || { echo "error: expected binary not found: $BIN" >&2; exit 1; }

ARCH_RE=''
case "$TARGET" in
  x86_64-unknown-linux-musl) ARCH_RE='x86-64' ;;
  aarch64-unknown-linux-musl) ARCH_RE='aarch64' ;;
esac
if ! file "$BIN" | grep -qE "ELF 64-bit LSB.*${ARCH_RE}"; then
  echo "error: $BIN is not an ELF 64-bit $ARCH_RE binary:" >&2
  file "$BIN" >&2
  exit 1
fi
if readelf -l "$BIN" 2>/dev/null | grep -q 'INTERP'; then
  echo "error: $BIN is dynamically linked; expected a static musl binary" >&2
  exit 1
fi

SIZE="$(wc -c < "$BIN" | tr -d ' ')"
echo "==> built $BIN ($SIZE bytes)"
if [ "$(uname -m)" = "x86_64" ] && [ "$TARGET" = "x86_64-unknown-linux-musl" ]; then
  "$BIN" --version
fi

if [ -n "$OUTPUT" ]; then
  case "$OUTPUT" in
    /*) ;;
    *) OUTPUT="$ORIG_PWD/$OUTPUT" ;;
  esac
  mkdir -p "$(dirname "$OUTPUT")"
  cp "$BIN" "$OUTPUT"
  echo "==> copied to $OUTPUT"
fi
