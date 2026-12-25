#!/usr/bin/env bash
# 将 croft 的 Linux 发布版编译为静态 musl 可执行文件。
#
# 发布构建固定使用普通 Cargo 与 `release` profile，确保上游的 SIMD 与
# raw-syscall 快路径保持开启。
#
# 用法：
#   ./release.sh [--target <triple>] [--output <path>]
#
# 默认目标为 x86_64-unknown-linux-musl，产物输出到
# target/<triple>/release/croft。已安装 cargo-zigbuild 与 zig 时使用与 CI
# 相同的交叉工具链；否则通过 musl-tools 的 musl-gcc 包装器
# 编译 x86_64 musl 目标。
set -euo pipefail

ORIG_PWD="$PWD"
REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$REPO_ROOT"

TARGET="x86_64-unknown-linux-musl"
OUTPUT=""
while [ $# -gt 0 ]; do
  case "$1" in
    --target)
      [ $# -ge 2 ] || { echo "错误：--target 需要一个值" >&2; exit 2; }
      TARGET="$2"
      shift 2
      ;;
    --output|-o)
      [ $# -ge 2 ] || { echo "错误：$1 需要一个值" >&2; exit 2; }
      OUTPUT="$2"
      shift 2
      ;;
    -h|--help)
      sed -n '2,13p' "${BASH_SOURCE[0]}"
      exit 0
      ;;
    *)
      echo "错误：未知参数：$1" >&2
      exit 2
      ;;
  esac
done

case "$TARGET" in
  x86_64-unknown-linux-musl|aarch64-unknown-linux-musl) ;;
  *)
    echo "错误：需要 Linux musl 目标，收到：$TARGET" >&2
    exit 2
    ;;
esac

# 不允许调用者的 rustc wrapper 影响本次发布构建。
unset RUSTC_WRAPPER RUSTC_WORKSPACE_WRAPPER CARGO_BUILD_RUSTC_WRAPPER

# rust-toolchain.toml 固定的工具链必须安装目标标准库。
if command -v rustup >/dev/null 2>&1; then
  if ! rustup target list --installed 2>/dev/null | grep -qx "$TARGET"; then
    echo "==> 正在向固定工具链添加 Rust 目标 $TARGET"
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
    echo "错误：$TARGET 需要 cargo-zigbuild + zig（与 CI 相同）" >&2
    echo "提示：python3 -m pip install ziglang && cargo install cargo-zigbuild --locked" >&2
    exit 1
  fi
  if [ -z "${!cc_var:-}" ]; then
    if ! command -v musl-gcc >/dev/null 2>&1; then
      echo "错误：构建 $TARGET 需要 cargo-zigbuild + zig，或 musl-gcc（musl-tools）" >&2
      echo "提示：python3 -m pip install ziglang && cargo install cargo-zigbuild --locked" >&2
      exit 1
    fi
    # Debian/Ubuntu 的 musl-gcc 不会搜索 /usr/include/linux 与
    # /usr/include/x86_64-linux-gnu 下的内核 UAPI 头文件。将其放在 musl
    # 头文件之后搜索，使 `<linux/futex.h>`（src/cold_pager.c）可被找到。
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
[ -x "$BIN" ] || { echo "错误：未找到预期的二进制：$BIN" >&2; exit 1; }

ARCH_RE=''
case "$TARGET" in
  x86_64-unknown-linux-musl) ARCH_RE='x86-64' ;;
  aarch64-unknown-linux-musl) ARCH_RE='aarch64' ;;
esac
if ! file "$BIN" | grep -qE "ELF 64-bit LSB.*${ARCH_RE}"; then
  echo "错误：$BIN 不是 ELF 64 位 $ARCH_RE 二进制：" >&2
  file "$BIN" >&2
  exit 1
fi
if readelf -l "$BIN" 2>/dev/null | grep -q 'INTERP'; then
  echo "错误：$BIN 是动态链接的；需要静态 musl 二进制" >&2
  exit 1
fi

SIZE="$(wc -c < "$BIN" | tr -d ' ')"
echo "==> 已生成 $BIN（$SIZE 字节）"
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
  echo "==> 已复制到 $OUTPUT"
fi
