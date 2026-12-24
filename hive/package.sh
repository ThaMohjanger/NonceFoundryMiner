#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir "$tmp/noncefoundryminer"
install -m 755 "${1:-target/release/noncefoundryminer}" hive/h-*.sh "$tmp/noncefoundryminer/"
install -m 644 hive/h-manifest.conf LICENSE README.md "$tmp/noncefoundryminer/"
tar -C "$tmp" --owner=0 --group=0 -czf "${2:-noncefoundryminer-1.2.0.tar.gz}" noncefoundryminer
