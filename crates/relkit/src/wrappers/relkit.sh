#!/bin/sh
# relkit wrapper: runs the relkit release that the pin beside this file names.
# Written by `relkit update`; review a change like code.
#
# The pin is this file's name with `.pin` added: .github/relkit reads
# .github/relkit.pin, and the guard's copy in hooks/relkit-guard/ reads the copy of
# the pin beside it. A build already in the cache runs after `uname` alone. Otherwise
# the pinned archive for this system is downloaded with curl into the cache's
# .partial/<unique>/, its size and then its SHA-256 digest are checked against the
# pin, relkit is unpacked from where the release puts it and published under the
# archive's digest without writing over an existing entry. RELKIT_DOWNLOAD_URL
# replaces the pinned url; the size and digest are checked all the same.
#
# Any failure of the wrapper exits 3 with a message starting `relkit wrapper:`, and
# relkit itself has not run.

part=

fail() {
  echo "relkit wrapper: $*" >&2
  if [ -n "$part" ]; then
    rm -rf "$part"
  fi
  exit 3
}

pin=$0.pin
[ -f "$pin" ] || fail "no pin beside the wrapper: $pin"

system=$(uname -sm) || fail "uname could not tell this system"
case $system in
  "Linux x86_64" | "Linux amd64") target=x86_64-unknown-linux-gnu ;;
  "Linux aarch64" | "Linux arm64") target=aarch64-unknown-linux-gnu ;;
  "Darwin x86_64") target=x86_64-apple-darwin ;;
  "Darwin arm64") target=aarch64-apple-darwin ;;
  MINGW*" "* | MSYS*" "* | CYGWIN*" "*) target=x86_64-pc-windows-msvc ;;
  *) fail "no build for $system is pinned in $pin" ;;
esac

format=
version=
url=
file=
while read -r key first second third fourth extra; do
  case $key in
    "" | "#"*) continue ;;
  esac
  if [ -z "$format" ]; then
    if [ "$key" != format ] || [ "$first" != 1 ] || [ -n "$second" ]; then
      fail "$pin is not a pin of format 1"
    fi
    format=1
    continue
  fi
  case $key in
    version) version=$first ;;
    url) url=$first ;;
    asset)
      if [ "$first" = "$target" ]; then
        [ -z "$file" ] || fail "$pin names $target twice"
        file=$second
        size=$third
        sha256=$fourth
      fi
      ;;
    *) fail "$pin has an unknown key: $key" ;;
  esac
done <"$pin"

[ -n "$format" ] || fail "$pin is not a pin of format 1"
[ -n "$file" ] || fail "no build for $target is pinned in $pin"
case $file in
  "" | .* | */* | *\\*) fail "$pin names an archive that is not a plain file name: $file" ;;
esac
case $size in
  "" | *[!0-9]*) fail "$pin gives no size in bytes for $file" ;;
esac
case $sha256 in
  *[!0-9a-f]*) fail "$pin gives no SHA-256 digest for $file" ;;
esac
[ ${#sha256} -eq 64 ] || fail "$pin gives no SHA-256 digest for $file"

case $target in
  *-windows-*)
    [ -n "${LOCALAPPDATA:-}" ] || fail "LOCALAPPDATA is not set, so there is no cache for relkit"
    cache=$LOCALAPPDATA/relkit/bin
    executable=relkit.exe
    ;;
  *-apple-darwin)
    [ -n "${HOME:-}" ] || fail "HOME is not set, so there is no cache for relkit"
    cache=$HOME/Library/Caches/relkit/bin
    executable=relkit
    ;;
  *)
    case ${XDG_CACHE_HOME:-} in
      /*) cache=$XDG_CACHE_HOME/relkit/bin ;;
      *)
        [ -n "${HOME:-}" ] || fail "HOME is not set, so there is no cache for relkit"
        cache=$HOME/.cache/relkit/bin
        ;;
    esac
    executable=relkit
    ;;
esac

entry=$cache/$sha256/$executable
if [ -f "$entry" ]; then
  exec "$entry" "$@"
fi

if [ -n "${RELKIT_DOWNLOAD_URL:-}" ]; then
  base=$RELKIT_DOWNLOAD_URL
  source=RELKIT_DOWNLOAD_URL
else
  base=$url
  source="the url of $pin"
fi
[ -n "$base" ] || fail "$pin names no url to download relkit from"
command -v curl >/dev/null 2>&1 || fail "curl is needed to download relkit $version and is not on PATH"

mkdir -p "$cache/.partial" || fail "cannot create $cache/.partial"
part=$(mktemp -d "$cache/.partial/run.XXXXXXXX") || fail "cannot create a staging directory in $cache/.partial"
archive=$part/$file
# Neither the address nor curl's own message is shown: either may carry credentials.
curl -fsL -o "$archive" "${base%/}/$file" ||
  fail "could not download $file of relkit $version from $source (curl exit $?)"

actual=$(wc -c <"$archive") || fail "cannot measure the downloaded $file"
actual=${actual##* }
[ "$actual" = "$size" ] ||
  fail "the downloaded $file is $actual bytes, and $pin names $size"
if command -v sha256sum >/dev/null 2>&1; then
  digest=$(sha256sum <"$archive")
elif command -v shasum >/dev/null 2>&1; then
  digest=$(shasum -a 256 <"$archive")
else
  fail "neither sha256sum nor shasum is on PATH to check the downloaded $file"
fi
digest=${digest%% *}
[ "$digest" = "$sha256" ] ||
  fail "the downloaded $file has SHA-256 $digest, and $pin names $sha256"

case $file in
  *.tar.gz)
    member=${file%.tar.gz}/$executable
    tar -xzf "$archive" -C "$part" "$member" 2>/dev/null
    ;;
  *.zip)
    member=$executable
    if [ -n "${SYSTEMROOT:-}" ] && [ -f "$SYSTEMROOT/System32/tar.exe" ]; then
      "$SYSTEMROOT/System32/tar.exe" -xf "$archive" -C "$part" "$member" 2>/dev/null
    elif command -v unzip >/dev/null 2>&1; then
      unzip -q "$archive" "$member" -d "$part" 2>/dev/null
    else
      fail "neither tar.exe nor unzip is there to unpack $file"
    fi
    ;;
  *) fail "$pin names $file, which is neither a .tar.gz nor a .zip archive" ;;
esac
staged=$part/$member
[ -f "$staged" ] || fail "$file holds no $member where the release puts it"
case $executable in
  relkit) chmod 755 "$staged" || fail "cannot make $staged executable" ;;
esac

# The entry's directory appears only now, and the entry only by a new hard link: an
# existing entry is never written over, and a run that loses the race runs the
# winner's file.
mkdir -p "$cache/$sha256" || fail "cannot create $cache/$sha256"
if ! ln "$staged" "$entry" 2>/dev/null && [ ! -f "$entry" ]; then
  fail "cannot publish relkit $version as $entry"
fi
rm -rf "$part"
exec "$entry" "$@"
