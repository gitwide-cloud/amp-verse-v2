#!/usr/bin/env bash
set -eu
cd "$(dirname "$0")/.."
cargo run --quiet -p amp-api --bin gen-ts > ui/api/types.ts.tmp
mv ui/api/types.ts.tmp ui/api/types.ts
