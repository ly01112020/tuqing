#!/bin/sh
# Sourced by the Linux and macOS entry points from the repository root.
set -eu

host=$(rustc -vV | sed -n 's/^host: //p')
case "$platform:$host" in
    linux:x86_64-unknown-linux-gnu|macos:x86_64-apple-darwin) arch=x64 ;;
    linux:aarch64-unknown-linux-gnu|macos:aarch64-apple-darwin) arch=arm64 ;;
    *) echo "Unsupported Rust host for $platform: $host" >&2; exit 1 ;;
esac

pkg=$(cargo pkgid --locked)
version=${pkg##*#}
version=${version#tuqing@}
name="tuqing-v$version-$platform-$arch"
dist=${TUQING_DIST_DIR:-dist}

cargo build --locked --release --bin tuqing --target "$host" --target-dir target
binary="target/$host/release/tuqing"
test -x "$binary" || { echo "Missing executable: $binary" >&2; exit 1; }

mkdir -p "$dist"
stage=$(mktemp -d "$dist/.tuqing.XXXXXX")
trap 'rm -rf "$stage"' EXIT
trap 'exit 1' HUP INT TERM
payload="$stage/$name"
mkdir "$payload"
cp README.md LICENSE codec-NOTICES imagequant-COPYRIGHT libwebp-COPYING libwebp-PATENTS "$payload/"
