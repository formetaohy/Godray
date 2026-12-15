#!/bin/sh
set -eu

repository=formetaohy/Lampas

fail() {
  printf 'lampas: %s\n' "$1" >&2
  exit 1
}

[ "$(uname -s)" = Linux ] || fail "Linux is required"
case "$(uname -m)" in
  x86_64|amd64) ;;
  *) fail "x86_64 is required" ;;
esac

release=$(curl -fsSL -o /dev/null -w '%{url_effective}' "https://github.com/${repository}/releases/latest") || fail "cannot resolve latest release"
tag=${release##*/}
version=${tag#v}
[ "$tag" != "$release" ] && [ -n "$version" ] || fail "cannot resolve latest release"

base="https://github.com/${repository}/releases/download/${tag}"
archive="lampas-${version}-linux-x64.tar.gz"
tmp=$(mktemp -d)
update_dir=""
trap 'rm -rf "$tmp" ${update_dir:+"$update_dir"}' EXIT HUP INT TERM

curl -fsSL "${base}/${archive}" -o "${tmp}/${archive}" || fail "cannot download ${archive}"
curl -fsSL "${base}/SHA256SUMS" -o "${tmp}/SHA256SUMS" || fail "cannot download SHA256SUMS"

expected=$(awk -v name="${archive}" '{ file = $2; sub(/^\*/, "", file); if (file == name) { print $1 } }' "${tmp}/SHA256SUMS")
[ -n "$expected" ] || fail "checksum missing for ${archive}"
actual=$(sha256sum "${tmp}/${archive}" | awk '{ print $1 }')
[ "$expected" = "$actual" ] || fail "checksum mismatch for ${archive}"

data_dir="${XDG_DATA_HOME:-$HOME/.local/share}"
install_dir="${data_dir}/lampas"
bin_dir="${HOME}/.local/bin"
mkdir -p "$install_dir" "$bin_dir"
update_dir="${install_dir}/.update.$$"
mkdir -p "$update_dir"
tar -xzf "${tmp}/${archive}" -C "$update_dir"
for file in lampas liblampas_capture.so liblampas_direct3d.so; do
  mv -f "${update_dir}/${file}" "${install_dir}/${file}"
done
rmdir "$update_dir"
update_dir=""
ln -sf "${install_dir}/lampas" "${bin_dir}/lampas"
case ":${PATH}:" in
  *":${bin_dir}:"*) ;;
  *) printf 'Add %s to PATH\n' "$bin_dir" ;;
esac
printf 'installed lampas %s at %s\n' "$version" "${install_dir}/lampas"
