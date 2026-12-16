#!/bin/sh
set -eu

repository=formetaohy/Lampas

fail() {
  printf 'lampas: %s\n' "$1" >&2
  exit 1
}

[ "$(uname -s)" = Darwin ] || fail "macOS is required"
[ "$(uname -m)" = arm64 ] || fail "arm64 is required"

release=$(curl -fsSL -o /dev/null -w '%{url_effective}' "https://github.com/${repository}/releases/latest") || fail "cannot resolve latest release"
case "$release" in
  */tag/*) ;;
  *) fail "cannot resolve latest release" ;;
esac
tag=${release##*/}
version=${tag#v}
[ -n "$version" ] || fail "cannot resolve latest release"

base="https://github.com/${repository}/releases/download/${tag}"
archive="lampas-${version}-macos-arm64.tar.gz"
tmp=$(mktemp -d)
update_dir=""
trap 'rm -rf "$tmp" ${update_dir:+"$update_dir"}' EXIT HUP INT TERM

curl -fsSL "${base}/${archive}" -o "${tmp}/${archive}" || fail "cannot download ${archive}"
curl -fsSL "${base}/SHA256SUMS" -o "${tmp}/SHA256SUMS" || fail "cannot download SHA256SUMS"

expected=$(awk -v name="${archive}" '{ file = $2; sub(/^\*/, "", file); if (file == name) { print $1 } }' "${tmp}/SHA256SUMS")
[ -n "$expected" ] || fail "checksum missing for ${archive}"
actual=$(shasum -a 256 "${tmp}/${archive}" | awk '{ print $1 }')
[ "$expected" = "$actual" ] || fail "checksum mismatch for ${archive}"

data_dir="${XDG_DATA_HOME:-$HOME/.local/share}"
install_dir="${data_dir}/lampas"
bin_dir="${HOME}/.local/bin"
mkdir -p "$install_dir" "$bin_dir"
update_dir="${install_dir}/.update.$$"
mkdir -p "$update_dir"
tar -xzf "${tmp}/${archive}" -C "$update_dir"
for file in lampas liblampas_capture.dylib liblampas_direct3d.dylib liblampas_metal.dylib; do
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
    profile="${HOME}/.zprofile"
    if ! grep -Fqs '.local/bin' "$profile" 2>/dev/null; then
      printf '\nexport PATH="$HOME/.local/bin:$PATH"\n' >> "$profile"
    fi
    printf 'Open a new terminal or run: source %s\n' "$profile"
    ;;
esac
printf 'installed lampas %s at %s\n' "$version" "${install_dir}/lampas"
