#!/usr/bin/env bash
# Serves a throwaway home with synthetic data, for developing the apps and the
# console. Everything in it is made up.
#
#   tools/apps/dev-home.sh FOLDER PORT [GOOGLE_PORT]
#
# FOLDER is created on the first run and reused after that; it must not be a
# home that this script did not make. GOOGLE_PORT (default PORT + 10) is where
# the fake Google listens. MIRRORSELF_BIN names the binary.
set -euo pipefail

usage() { sed -n '2,10p' "$0" | sed 's/^# \{0,1\}//' >&2; exit 2; }
[[ $# -ge 2 ]] || usage
dir="$1"; port="$2"; google_port="${3:-$((port + 10))}"
root="$(cd "$(dirname "$0")/../.." && pwd)"
bin="${MIRRORSELF_BIN:-$root/target/debug/mirrorself}"
marker="$dir/.synthetic-dev-home"
[[ -x "$bin" ]] || { echo "no binary at $bin; run cargo build, or set MIRRORSELF_BIN" >&2; exit 1; }
if [[ -e "$dir" && ! -e "$marker" ]]; then
  echo "$dir exists and was not made by this script" >&2; exit 1
fi
unset MIRRORSELF_HOME
ms() { "$bin" --home "$dir/home" "$@"; }

if [[ ! -e "$marker" ]]; then
  mkdir -p "$dir"; touch "$marker"
  ms init >/dev/null
  # Recorded OCR, so nothing runs Apple Vision and every machine reads the same.
  cat >>"$dir/home/mirrorself.toml" <<EOF

[ocr]
provider = "recorded:$root/fixtures/reports/acceptance"
EOF
  ms dev synth-apple-health --days 120 --out "$dir/health.zip" >/dev/null
  ms import apple-health "$dir/health.zip" --no-process >/dev/null
  for f in "$root"/fixtures/alipay/*.csv "$root"/fixtures/feishu/*.json \
           "$root"/fixtures/files/{itinerary.pdf,note.md,photo_gps_time.jpg,photo_exif.jpg}; do
    ms import auto "$f" --no-process >/dev/null
  done
  for f in "$root"/fixtures/reports/acceptance/*.pdf; do
    ms import report "$f" --no-process >/dev/null
  done
  ms process >/dev/null || echo "some files could not be processed; see: $bin --home $dir/home process" >&2
fi

python3 "$root/tools/apps/fake-google.py" "$google_port" &
google=$!
trap 'kill "$google" 2>/dev/null || true' EXIT

# Google sign-in, once the binary has it.
if ms auth --help >/dev/null 2>&1 && ! grep -q '^\[auth.google\]' "$dir/home/mirrorself.toml"; then
  cat >>"$dir/home/mirrorself.toml" <<EOF

[auth.google]
client_id = "fake-client.apps.googleusercontent.com"
allowed_emails = ["owner@example.com"]
authorize_url = "http://127.0.0.1:$google_port/o/oauth2/v2/auth"
token_url = "http://127.0.0.1:$google_port/token"
EOF
  printf 'fake-secret' | ms auth google set-secret
fi

echo "home:      http://127.0.0.1:$port"
echo "API token: $dir/home/api.token"
ms serve --addr "127.0.0.1:$port"
