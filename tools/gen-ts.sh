#!/usr/bin/env bash
set -eu
cd "$(dirname "$0")/.."
node --experimental-strip-types --no-warnings tools/skin-tokens.mjs
cargo run --quiet -p amp-api --bin gen-ts > ui/api/types.ts.tmp
mv ui/api/types.ts.tmp ui/api/types.ts
cargo run --quiet -p amp-library --bin gen-library > ui/api/library.ts.tmp
mv ui/api/library.ts.tmp ui/api/library.ts
cargo run --quiet -p amp-player --bin gen-player > ui/api/player.ts.tmp
mv ui/api/player.ts.tmp ui/api/player.ts
cargo run --quiet -p amp-playlists --bin gen-playlists > ui/api/playlists.ts.tmp
mv ui/api/playlists.ts.tmp ui/api/playlists.ts
cargo run --quiet -p amp-podcasts --bin gen-podcasts > ui/api/podcasts.ts.tmp
mv ui/api/podcasts.ts.tmp ui/api/podcasts.ts
cargo run --quiet -p amp-ui --bin gen-ui > ui/api/ui.ts.tmp
mv ui/api/ui.ts.tmp ui/api/ui.ts
cargo run --quiet -p amp-genius --bin gen-genius > ui/api/genius.ts.tmp
mv ui/api/genius.ts.tmp ui/api/genius.ts
cargo run --quiet -p amp-stems --bin gen-stems > ui/api/stems.ts.tmp
mv ui/api/stems.ts.tmp ui/api/stems.ts
for engine in updater skins addons dj dj-ai cast discord remote lab downloader; do
  cargo run --quiet -p "amp-$engine" --bin "gen-$engine" > "ui/api/$engine.ts.tmp"
  mv "ui/api/$engine.ts.tmp" "ui/api/$engine.ts"
done
cargo run --quiet -p amp-server-engine --bin gen-server > ui/api/server.ts.tmp
mv ui/api/server.ts.tmp ui/api/server.ts
