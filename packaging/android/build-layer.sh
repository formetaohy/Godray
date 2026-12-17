#!/bin/sh
set -eu

output=${1:-dist/android}
ndk="${ANDROID_NDK_HOME:-${ANDROID_NDK_ROOT:-}}"
if [ -z "$ndk" ] && [ -n "${ANDROID_HOME:-}" ] && [ -d "${ANDROID_HOME}/ndk" ]; then
  ndk=$(ls -d "${ANDROID_HOME}"/ndk/* | sort -V | tail -n 1)
fi
if [ -z "$ndk" ] || [ ! -d "$ndk" ]; then
  printf 'lampas: set ANDROID_NDK_HOME to an Android NDK\n' >&2
  exit 1
fi
if ! command -v cargo-ndk >/dev/null 2>&1; then
  printf 'lampas: cargo-ndk is required\n' >&2
  exit 1
fi

ANDROID_NDK_HOME="$ndk" cargo ndk -t arm64-v8a -t x86_64 -o "$output" build -p lampas-capture --release --locked
ANDROID_NDK_HOME="$ndk" cargo ndk -t arm64-v8a -t x86_64 -o "$output" build -p lampas --bin lampas --release --locked
for abi in arm64-v8a x86_64; do
  mv "$output/$abi/liblampas_capture.so" "$output/$abi/libVkLayer_LAMPAS_capture.so"
done
