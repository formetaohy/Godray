#!/bin/sh
set -eu

repository=formetaohy/Godray

interactive=0
if [ -t 1 ] && [ "${TERM:-}" != dumb ]; then
  interactive=1
fi

bold_green=''
dim=''
reset=''
if [ "$interactive" -eq 1 ] && [ -z "${NO_COLOR:-}" ]; then
  bold_green=$(printf '\033[1;32m')
  dim=$(printf '\033[2m')
  reset=$(printf '\033[0m')
fi

fail() {
  printf 'godray: %s\n' "$1" >&2
  exit 1
}

row() {
  printf '  %s%-8s%s  %s\n' "$dim" "$1" "$reset" "$2"
}

format_size() {
  bytes=$1
  if [ "$bytes" -ge 1073741824 ]; then
    printf '%d.%d GB' $((bytes / 1073741824)) $(( (bytes % 1073741824) * 10 / 1073741824 ))
  elif [ "$bytes" -ge 1048576 ]; then
    printf '%d.%d MB' $((bytes / 1048576)) $(( (bytes % 1048576) * 10 / 1048576 ))
  elif [ "$bytes" -ge 1024 ]; then
    printf '%d.%d KB' $((bytes / 1024)) $(( (bytes % 1024) * 10 / 1024 ))
  else
    printf '%d B' "$bytes"
  fi
}

display_path() {
  case "$1" in
    "$HOME"/*) printf '~%s' "${1#"$HOME"}" ;;
    *) printf '%s' "$1" ;;
  esac
}

progress_width=0
render_progress() {
  received=$1
  total=$2
  width=24
  if [ "$total" -gt 0 ]; then
    percent=$((received * 100 / total))
    [ "$percent" -le 100 ] || percent=100
    filled=$((percent * width / 100))
    bar=''
    index=0
    while [ "$index" -lt "$width" ]; do
      if [ "$index" -lt "$filled" ]; then
        bar="${bar}#"
      else
        bar="${bar}-"
      fi
      index=$((index + 1))
    done
    if [ "$percent" -lt 10 ]; then
      percent_text="  ${percent}%"
    elif [ "$percent" -lt 100 ]; then
      percent_text=" ${percent}%"
    else
      percent_text="100%"
    fi
    if [ "$received" -ge "$total" ]; then
      size_text=$(format_size "$total")
    else
      size_text="$(format_size "$received") / $(format_size "$total")"
    fi
    line="            [$bar] ${percent_text}  ${size_text}"
  else
    line="            $(format_size "$received") downloaded"
  fi
  length=${#line}
  pad=''
  index=$length
  while [ "$index" -lt "$progress_width" ]; do
    pad="${pad} "
    index=$((index + 1))
  done
  progress_width=$length
  printf '\r%s%s' "$line" "$pad"
}

case "$(uname -s)" in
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
row platform "$platform"

release=$(curl -fsSIL -o /dev/null -w '%{url_effective}' "https://github.com/${repository}/releases/latest") || fail "cannot resolve latest release"
case "$release" in
  */tag/*) ;;
  *) fail "cannot resolve latest release" ;;
esac
tag=${release##*/}
version=${tag#v}
[ -n "$version" ] || fail "cannot resolve latest release"
row release "$tag"

base="https://github.com/${repository}/releases/download/${tag}"
archive="godray-${version}-${platform}.tar.gz"
tmp=$(mktemp -d)
update_dir=""
trap 'rm -rf "$tmp" ${update_dir:+"$update_dir"}' EXIT HUP INT TERM

headers=$(curl -fsSIL "${base}/${archive}") || fail "cannot download ${archive}"
total=$(printf '%s\n' "$headers" | awk 'tolower($1) == "content-length:" { gsub(/\r/, "", $2); value = $2 } END { print value }')
[ -n "$total" ] || total=0

if [ "$interactive" -eq 1 ]; then
  row download "$archive"
  : > "${tmp}/${archive}"
  status_file="${tmp}/status"
  (
    if curl -fsSL "${base}/${archive}" -o "${tmp}/${archive}"; then
      printf 0 > "$status_file"
    else
      printf 1 > "$status_file"
    fi
  ) &
  download_pid=$!
  while [ ! -f "$status_file" ]; do
    received=$(wc -c < "${tmp}/${archive}")
    received=${received##* }
    render_progress "$received" "$total"
    sleep 0.2
  done
  wait "$download_pid"
  if [ "$(cat "$status_file")" != 0 ]; then
    printf '\n' >&2
    fail "cannot download ${archive}"
  fi
  received=$(wc -c < "${tmp}/${archive}")
  received=${received##* }
  render_progress "$received" "$total"
  printf '\n'
else
  curl -fsSL "${base}/${archive}" -o "${tmp}/${archive}" || fail "cannot download ${archive}"
  bytes=$(wc -c < "${tmp}/${archive}")
  bytes=${bytes##* }
  row download "${archive} ($(format_size "$bytes"))"
fi

curl -fsSL "${base}/SHA256SUMS" -o "${tmp}/SHA256SUMS" || fail "cannot download SHA256SUMS"

expected=$(awk -v name="${archive}" '{ file = $2; sub(/^\*/, "", file); if (file == name) { print $1 } }' "${tmp}/SHA256SUMS")
[ -n "$expected" ] || fail "checksum missing for ${archive}"
if command -v sha256sum >/dev/null 2>&1; then
  actual=$(sha256sum "${tmp}/${archive}" | awk '{ print $1 }')
else
  actual=$(shasum -a 256 "${tmp}/${archive}" | awk '{ print $1 }')
fi
[ "$expected" = "$actual" ] || fail "checksum mismatch for ${archive}"
row checksum 'sha256 verified'

data_dir="${XDG_DATA_HOME:-$HOME/.local/share}"
install_dir="${data_dir}/godray"
bin_dir="${HOME}/.local/bin"

mkdir -p "$install_dir"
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
row install "$(display_path "$install_dir")"

mkdir -p "$bin_dir"
wrapper="${bin_dir}/godray"
rm -f "$wrapper"
printf '#!/bin/sh\nexec "%s" "$@"\n' "${install_dir}/godray" > "$wrapper"
chmod 755 "$wrapper"
activate=''
case ":${PATH}:" in
  *":${bin_dir}:"*)
    row path 'already on PATH'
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
    profile_display=$(display_path "$profile")
    if grep -Fqs '.local/bin' "$profile" 2>/dev/null; then
      row path "already in ${profile_display}"
    else
      printf '\n%s\n' "$line" >> "$profile"
      row path "added to ${profile_display}"
    fi
    activate="source ${profile_display} && "
    ;;
esac

printf '\n'
if [ -n "$activate" ]; then
  printf '  %s%s%s\n' "$bold_green" "godray ${version} installed; run: ${activate}godray help" "$reset"
else
  printf '  %s%s%s\n' "$bold_green" "godray ${version} installed; run 'godray help' to get started" "$reset"
fi
