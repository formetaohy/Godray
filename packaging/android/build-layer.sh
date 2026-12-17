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
if command -v python3 >/dev/null 2>&1; then
  python=python3
elif command -v python >/dev/null 2>&1; then
  python=python
else
  printf 'lampas: python3 is required to package the replay helper APK\n' >&2
  exit 1
fi

ANDROID_NDK_HOME="$ndk" cargo ndk -P 26 -t arm64-v8a -t x86_64 -o "$output" build -p lampas-capture --release --locked
ANDROID_NDK_HOME="$ndk" cargo ndk -P 26 -t arm64-v8a -t x86_64 -o "$output" build -p lampas-android --release --locked
for abi in arm64-v8a x86_64; do
  mv "$output/$abi/liblampas_capture.so" "$output/$abi/libVkLayer_LAMPAS_capture.so"
  "$python" packaging/android/build_apk.py \
    --abi "$abi" \
    --native "$output/$abi/liblampas_replay.so" \
    --output "$output/$abi/lampas-replay.apk"
  rm -f "$output/$abi"/liblampas_*.so
done
