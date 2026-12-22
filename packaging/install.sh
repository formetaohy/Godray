#!/bin/sh
set -eu

repository=formetaohy/Lampas

fail() {
  printf 'lampas: %s\n' "$1" >&2
  exit 1
}

os=$(uname -s)
case "$os" in
  Linux)
    case "$(uname -m)" in
      x86_64|amd64) platform=linux-x64 ;;
      *) fail "x86_64 is required" ;;
    esac
    files="lampas liblampas_capture.so liblampas_direct3d.so liblampas_metal.so"
    ;;
  Darwin)
    [ "$(uname -m)" = arm64 ] || fail "arm64 is required"
    platform=macos-arm64
    files="lampas liblampas_capture.dylib liblampas_direct3d.dylib liblampas_metal.dylib"
    ;;
  *)
    fail "Linux or macOS is required"
    ;;
esac

release=$(curl -fsSL -o /dev/null -w '%{url_effective}' "https://github.com/${repository}/releases/latest") || fail "cannot resolve latest release"
case "$release" in
  */tag/*) ;;
  *) fail "cannot resolve latest release" ;;
esac
tag=${release##*/}
version=${tag#v}
[ -n "$version" ] || fail "cannot resolve latest release"

base="https://github.com/${repository}/releases/download/${tag}"
archive="lampas-${version}-${platform}.tar.gz"
tmp=$(mktemp -d)
update_dir=""
trap 'rm -rf "$tmp" ${update_dir:+"$update_dir"}' EXIT HUP INT TERM

curl -fsSL "${base}/${archive}" -o "${tmp}/${archive}" || fail "cannot download ${archive}"
curl -fsSL "${base}/SHA256SUMS" -o "${tmp}/SHA256SUMS" || fail "cannot download SHA256SUMS"

expected=$(awk -v name="${archive}" '{ file = $2; sub(/^\*/, "", file); if (file == name) { print $1 } }' "${tmp}/SHA256SUMS")
[ -n "$expected" ] || fail "checksum missing for ${archive}"
if command -v sha256sum >/dev/null 2>&1; then
  actual=$(sha256sum "${tmp}/${archive}" | awk '{ print $1 }')
else
  actual=$(shasum -a 256 "${tmp}/${archive}" | awk '{ print $1 }')
fi
[ "$expected" = "$actual" ] || fail "checksum mismatch for ${archive}"

data_dir="${XDG_DATA_HOME:-$HOME/.local/share}"
install_dir="${data_dir}/lampas"
bin_dir="${HOME}/.local/bin"
mkdir -p "$install_dir" "$bin_dir"
update_dir="${install_dir}/.update.$$"
mkdir -p "$update_dir"
tar -xzf "${tmp}/${archive}" -C "$update_dir"
for file in $files; do
  rm -f "${install_dir}/${file}.old"
  mv -f "${update_dir}/${file}" "${install_dir}/${file}"
done
[ -d "${update_dir}/android" ] || fail "archive is missing android"
rm -rf "${install_dir}/android"
mv -f "${update_dir}/android" "${install_dir}/android"
rmdir "$update_dir"
update_dir=""
wrapper="${bin_dir}/lampas"
rm -f "$wrapper"
printf '#!/bin/sh\nexec "%s" "$@"\n' "${install_dir}/lampas" > "$wrapper"
chmod 755 "$wrapper"
case ":${PATH}:" in
  *":${bin_dir}:"*) ;;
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
    if ! grep -Fqs '.local/bin' "$profile" 2>/dev/null; then
      printf '\n%s\n' "$line" >> "$profile"
    fi
    printf 'Open a new terminal or run: source %s\n' "$profile"
    ;;
esac
printf 'installed lampas %s at %s\n' "$version" "${install_dir}/lampas"
