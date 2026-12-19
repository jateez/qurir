#!/usr/bin/env bash
# Leak checks for qurir. Needs nightly Rust (no sudo):
#   rustup toolchain install nightly --profile minimal --component miri,rust-src
#
#   scripts/leak-check.sh          LeakSanitizer over the core and vim tests
#   scripts/leak-check.sh --miri   ...plus Miri over the vim engine (slow, ~2 min)
#
# The window itself is checked on Windows by `cargo test -p qurir`
# (GPUI's entity leak detector, see crates/app/src/app/window_tests.rs).
set -uo pipefail
cd "$(dirname "$0")/.."
target=x86_64-unknown-linux-gnu
export ASAN_OPTIONS=detect_leaks=1
status=0

# Control: a program that leaks on purpose. If this isn't reported, the
# sanitizer isn't on and a clean run below would mean nothing.
control=$(mktemp -d)
trap 'rm -rf "$control"' EXIT
echo 'fn main() { std::mem::forget(Box::new([7u8; 4096])); }' > "$control/leak.rs"
rustc +nightly -Zsanitizer=address --target $target -o "$control/leak" "$control/leak.rs"
report=$("$control/leak" 2>&1)
if grep -q "LeakSanitizer: detected memory leaks" <<<"$report"; then
  echo "control: deliberate leak detected (sanitizer is on)"
else
  echo "control: deliberate leak NOT detected; the sanitizer isn't working" >&2
  exit 2
fi

echo "== LeakSanitizer: core + vim tests"
RUSTFLAGS="-Zsanitizer=address" cargo +nightly test -p qurir-core -p qurir-vim \
  --target $target --target-dir target/asan --lib || status=1

if [[ "${1:-}" == "--miri" ]]; then
  echo "== Miri: vim engine"
  cargo +nightly miri test -p qurir-vim --target-dir target/miri || status=1
fi

exit $status
