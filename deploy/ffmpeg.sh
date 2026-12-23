#!/bin/bash
# The ffmpeg that ws-transcode runs: from pinned sources, with x264 and with
# nothing else that the program does not use.
#
#   deploy/ffmpeg.sh build <dir>   puts these into <dir>, unless it holds them:
#                                  ffmpeg              the program
#                                  ffmpeg-licence.txt  its licences
#                                  ffmpeg-source.tar   its sources and this script
#   deploy/ffmpeg.sh key           names what a build depends on, for a cache
#   deploy/ffmpeg.sh outdated      fails if a newer version is out
#
# Needs gcc, which ffmpeg takes whatever CC says, make, git and curl. ffmpeg-source.tar needs no network:
# unpack it and run its ffmpeg.sh. CARGO_JOBS says how many processes compile.
set -euo pipefail
umask 022

# To update: take the new release, check its signature (ffmpeg-<version>.tar.xz.asc,
# with the key https://ffmpeg.org/ffmpeg-devel.asc, fingerprint
# FCF986EA15E6E293A5644F10B4322F04D67658D8), and write its SHA-256 here.
FFMPEG=9.1
FFMPEG_SHA256=1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433
# x264 has no releases: a commit of its branch `stable`. The digest is that of
# the archive git makes of it.
X264=b35605ace3ddf7c1a5d67a2eb553f034aef41d55
X264_SHA256=97011e241beb7322b21643d3c029b15d7d81018ae0332a44d1578ee11df00475
X264_GIT=https://code.videolan.org/videolan/x264.git
# The assembler of both. It reads their sources alone and is not shipped.
NASM=3.02
NASM_SHA256=87336eba53b4acfe917424ab5d500d2b0054d9f5148d35c2273ccf2cfb712f0d

here=$(realpath "$(dirname "$0")")
script=$here/$(basename "$0")

key() {
  { cat "$script"; gcc -dumpfullversion; uname -m; } | sha256sum | cut -d' ' -f1
}

download() { curl --proto '=https' --tlsv1.2 -sSfL --retry 3 -o "$2" "$1"; }

x264_archive() {
  git init -q "$2.git"
  git -C "$2.git" fetch -q --depth 1 "$X264_GIT" "$X264"
  git -C "$2.git" archive --format=tar --prefix=x264/ -o "$2" "$X264"
  rm -rf "$2.git"
}

# source_file <file> <sha256> <command> <address>: the source from beside this
# script, as in ffmpeg-source.tar, or else from its home.
source_file() {
  if [ -f "$here/$1" ]; then cp "$here/$1" "$sources/$1"; else "$3" "$4" "$sources/$1"; fi
  echo "$2  $sources/$1" | sha256sum --check --strict --quiet
  tar -xf "$sources/$1" -C "$work"
}

# What ws-transcode/src/ffmpeg.rs names, and nothing found on this machine.
# `--pkg-config=true` finds x264 by the two paths instead.
configure_ffmpeg() {
  ./configure --prefix=/usr --toolchain=hardened --x86asmexe=nasm \
    --disable-everything --disable-autodetect --disable-network --disable-doc --disable-debug \
    --disable-ffplay --disable-ffprobe --disable-avdevice \
    --enable-gpl --enable-libx264 --pkg-config=true \
    --extra-cflags=-I../x264 --extra-ldflags=-L../x264 --extra-libs='-lx264 -lm' \
    --enable-protocol=fd --enable-demuxer=mov --enable-parser=h264 --enable-decoder=h264 \
    --enable-filter=setpts,fps,scale,transpose,hflip,vflip \
    --enable-encoder=libx264 --enable-muxer=mp4
}

licence() {
  cat <<TEXT
This is ffmpeg $FFMPEG (https://ffmpeg.org) with x264 $X264
(https://www.videolan.org/developers/x264.html), under the GNU General Public
License, version 2 or later. Their sources and the script that built this
program are in the file whitespace-<version>-ffmpeg-source.tar, which comes
with the release archive.

TEXT
  cat "$work/ffmpeg-$FFMPEG/LICENSE.md" "$work/x264/AUTHORS" "$work/ffmpeg-$FFMPEG/COPYING.GPLv2"
}

compile() {
  local jobs=${CARGO_JOBS:-$(nproc)}
  export CC=gcc
  cd "$work/nasm-$NASM"
  ./configure
  make -j "$jobs" nasm
  export PATH=$PWD:$PATH
  cd "$work/x264"
  ./configure --enable-static --enable-pic --disable-cli --disable-opencl \
    --bit-depth=8 --chroma-format=420 \
    --extra-cflags='-fstack-protector-strong -U_FORTIFY_SOURCE -D_FORTIFY_SOURCE=2'
  make -j "$jobs"
  cd "$work/ffmpeg-$FFMPEG"
  configure_ffmpeg
  make -j "$jobs" ffmpeg
}

build() {
  local out
  mkdir -p "$1"
  out=$(realpath "$1")
  [ "$(cat "$out/key" 2>/dev/null)" != "$(key)" ] || return 0
  rm -f "$out/key"
  work=$(mktemp -d "$out/.build.XXXXXX")
  trap 'rm -rf "$work"' EXIT
  sources=$work/ffmpeg-source
  mkdir "$sources"
  source_file "nasm-$NASM.tar.xz" "$NASM_SHA256" download \
    "https://www.nasm.us/pub/nasm/releasebuilds/$NASM/nasm-$NASM.tar.xz"
  source_file x264.tar "$X264_SHA256" x264_archive "$X264_GIT"
  source_file "ffmpeg-$FFMPEG.tar.xz" "$FFMPEG_SHA256" download \
    "https://ffmpeg.org/releases/ffmpeg-$FFMPEG.tar.xz"
  cp "$script" "$sources/ffmpeg.sh"

  # A shell of its own, since bash ignores -e in the left side of ||.
  export -f compile configure_ffmpeg
  export work NASM FFMPEG
  bash -euo pipefail -c compile >"$out/build.log" 2>&1 || { tail -n 30 "$out/build.log" >&2; exit 1; }

  install -m 755 "$work/ffmpeg-$FFMPEG/ffmpeg" "$out/ffmpeg"
  licence >"$out/ffmpeg-licence.txt"
  tar -C "$work" --owner=0 --group=0 --sort=name -cf "$out/ffmpeg-source.tar" ffmpeg-source
  key >"$out/key"
}

# The newest release of all, not of the branch of ours: nobody says which fix
# of a branch was its last one.
outdated() {
  local newest stable old=0
  newest=$(curl --proto '=https' --tlsv1.2 -sSfL --retry 3 https://ffmpeg.org/releases/ |
    sed -n 's/.*href="ffmpeg-\([0-9.]*\)\.tar\.xz".*/\1/p' | sort -V | tail -n 1)
  stable=$(git ls-remote --exit-code "$X264_GIT" refs/heads/stable | cut -f1)
  [ -n "$newest" ] || { echo "https://ffmpeg.org/releases/ names no release" >&2; exit 1; }
  [ "$newest" = "$FFMPEG" ] || { echo "ffmpeg $newest is out, we ship $FFMPEG: https://ffmpeg.org/security.html" >&2; old=1; }
  [ "$stable" = "$X264" ] || { echo "x264 is at $stable, we ship $X264" >&2; old=1; }
  return "$old"
}

case ${1:-} in
  build) build "${2:?folder for the result}" ;;
  key) key ;;
  outdated) outdated ;;
  *) sed -n '2,14s/^# \{0,1\}//p' "$script" >&2; exit 2 ;;
esac
