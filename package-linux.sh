#!/bin/sh
set -eu
cd "$(dirname "$0")"
platform=linux
. ./scripts/package-common.sh

cp "$binary" "$payload/tuqing"
tar -czf "$stage/$name.tar.gz" -C "$stage" "$name"
mv -f "$stage/$name.tar.gz" "$dist/$name.tar.gz"
echo "Created $dist/$name.tar.gz"
