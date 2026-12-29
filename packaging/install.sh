#!/bin/sh
set -eu

repository=formetaohy/Godray
total_steps=7
current_step=0

fail() {
  printf 'godray: %s\n' "$1" >&2
  exit 1
}

step() {
  current_step=$((current_step + 1))
  printf '[%s/%s] %s\n' "$current_step" "$total_steps" "$1"
}

detail() {
  printf '      %s\n' "$1"
}

format_size() {
  awk -v bytes="$1" 'BEGIN {
    if (bytes >= 1048576) printf "%.1f MB", bytes / 1048576
    else if (bytes >= 1024) printf "%.1f KB", bytes / 1024
    else printf "%d B", bytes
  }'
}

step 'detecting platform'
os=$(uname -s)
case "$os" in
  Linux)
    case "$(uname -m)" in
      x86_64|amd64) platform=linux-x64 ;;
      *) fail "x86_64 is required" ;;
    esac
    files="godray libgodray_capture.so libgodray_direct3d.so libgodray_metal.so"
    ;;
  Darwin)
    [ "$(uname -m)" = arm64 ] || fail "arm64 is required"
    platform=macos-arm64
    files="godray libgodray_capture.dylib libgodray_direct3d.dylib libgodray_metal.dylib"
    ;;
  *)
    fail "Linux or macOS is required"
    ;;
esac
detail "$platform"

step 'resolving latest release'
release=$(curl -fsSIL -o /dev/null -w '%{url_effective}' "https://github.com/${repository}/releases/latest") || fail "cannot resolve latest release"
case "$release" in
  */tag/*) ;;
  *) fail "cannot resolve latest release" ;;
esac
tag=${release##*/}
version=${tag#v}
[ -n "$version" ] || fail "cannot resolve latest release"
detail "$tag"

base="https://github.com/${repository}/releases/download/${tag}"
archive="godray-${version}-${platform}.tar.gz"
tmp=$(mktemp -d)
update_dir=""
trap 'rm -rf "$tmp" ${update_dir:+"$update_dir"}' EXIT HUP INT TERM

step "downloading ${archive}"
if [ -t 2 ]; then
  stats=$(curl -fLS --progress-bar -w '%{size_download} %{time_total}' "${base}/${archive}" -o "${tmp}/${archive}") || fail "cannot download ${archive}"
else
  stats=$(curl -fsSL -w '%{size_download} %{time_total}' "${base}/${archive}" -o "${tmp}/${archive}") || fail "cannot download ${archive}"
fi
bytes=${stats%% *}
seconds=${stats##* }
detail "downloaded $(format_size "$bytes") in $(printf '%.1f' "$seconds")s"

step 'verifying checksum'
curl -fsSL "${base}/SHA256SUMS" -o "${tmp}/SHA256SUMS" || fail "cannot download SHA256SUMS"

expected=$(awk -v name="${archive}" '{ file = $2; sub(/^\*/, "", file); if (file == name) { print $1 } }' "${tmp}/SHA256SUMS")
[ -n "$expected" ] || fail "checksum missing for ${archive}"
if command -v sha256sum >/dev/null 2>&1; then
  actual=$(sha256sum "${tmp}/${archive}" | awk '{ print $1 }')
else
  actual=$(shasum -a 256 "${tmp}/${archive}" | awk '{ print $1 }')
fi
[ "$expected" = "$actual" ] || fail "checksum mismatch for ${archive}"
detail 'sha256 verified'

data_dir="${XDG_DATA_HOME:-$HOME/.local/share}"
install_dir="${data_dir}/godray"
bin_dir="${HOME}/.local/bin"

step 'extracting archive'
mkdir -p "$install_dir"
update_dir="${install_dir}/.update.$$"
mkdir -p "$update_dir"
tar -xzf "${tmp}/${archive}" -C "$update_dir"

step "installing to ${install_dir}"
for file in $files; do
  rm -f "${install_dir}/${file}.old"
  mv -f "${update_dir}/${file}" "${install_dir}/${file}"
done
[ -d "${update_dir}/android" ] || fail "archive is missing android"
rm -rf "${install_dir}/android"
mv -f "${update_dir}/android" "${install_dir}/android"
rmdir "$update_dir"
update_dir=""

step 'configuring PATH'
mkdir -p "$bin_dir"
wrapper="${bin_dir}/godray"
rm -f "$wrapper"
printf '#!/bin/sh\nexec "%s" "$@"\n' "${install_dir}/godray" > "$wrapper"
chmod 755 "$wrapper"
case ":${PATH}:" in
  *":${bin_dir}:"*)
    detail "PATH already includes ${bin_dir}"
    ;;
  *)
    shell_name=$(basename "${SHELL:-sh}")
    case "$shell_name" in
      zsh) profile="${HOME}/.zshrc" ;;
      bash) profile="${HOME}/.bashrc" ;;
      fish)
        profile="${HOME}/.config/fish/config.fish"
        mkdir -p "${HOME}/.config/fish"
        ;;
      *) profile="${HOME}/.profile" ;;
    esac
    if [ "$shell_name" = fish ]; then
      line="fish_add_path \"\$HOME/.local/bin\""
    else
      line="export PATH=\"\$HOME/.local/bin:\$PATH\""
    fi
    if grep -Fqs '.local/bin' "$profile" 2>/dev/null; then
      detail "PATH entry already present in ${profile}"
    else
      printf '\n%s\n' "$line" >> "$profile"
      detail "added ${bin_dir} to PATH in ${profile}"
    fi
    detail "open a new terminal or run: source ${profile}"
    ;;
esac

printf 'installed godray %s at %s\n' "$version" "${install_dir}/godray"
printf "run 'godray help' to get started\n"
