#!/usr/bin/env bash
set -euo pipefail

mkdir -p "$1"
cd "$1"
work=$PWD
jobs=${JOBS:-$(getconf _NPROCESSORS_ONLN 2>/dev/null || printf 2)}
if [[ $OSTYPE == darwin* ]]; then
  export MACOSX_DEPLOYMENT_TARGET=12.0
fi

fetch() {
  local name=$1 url=$2 hash=$3 actual
  if [[ ! -f $name ]]; then
    curl -fsSL --retry 3 "$url" -o "$name.part"
    mv "$name.part" "$name"
  fi
  if command -v sha256sum >/dev/null; then
    actual=$(sha256sum "$name")
  else
    actual=$(shasum -a 256 "$name")
  fi
  [[ ${actual%% *} == "$hash" ]]
}

fetch lame_3.100.orig.tar.gz https://deb.debian.org/debian/pool/main/l/lame/lame_3.100.orig.tar.gz ddfe36cab873794038ae2c1210557ad34857a4b6bdc515785d1da9e175b1da1e
fetch ffmpeg-9.1.tar.xz https://ffmpeg.org/releases/ffmpeg-9.1.tar.xz 1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433

tar xf lame_3.100.orig.tar.gz
tar xf ffmpeg-9.1.tar.xz
mkdir -p bin licenses

(
  cd lame-3.100
  CFLAGS="-O2 -std=gnu17 -Wno-error=implicit-function-declaration -Wno-error=incompatible-pointer-types" \
    ./configure --prefix="$work/lame" --disable-shared --enable-static --disable-frontend
  make -j "$jobs"
  make install
) > lame-build.log 2>&1 || { tail -80 lame-build.log; exit 1; }

platform=()
case "${MSYSTEM:-$OSTYPE}" in
  darwin*) platform+=(--enable-securetransport) ;;
  UCRT64|MINGW*|msys*) platform+=(--target-os=mingw32 --enable-schannel --extra-ldflags=-static) ;;
esac

(
  cd ffmpeg-9.1
  ./configure --cc="${CC:-gcc}" --disable-autodetect --enable-static --disable-shared --disable-debug \
    --disable-doc --disable-ffplay --disable-x86asm --enable-libmp3lame \
    --extra-cflags="-I$work/lame/include" --extra-ldflags="-L$work/lame/lib" "${platform[@]}"
  ext=$(awk -F= '$1 == "EXESUF" { print $2; found=1; exit } END { if (!found) exit 1 }' ffbuild/config.mak)
  make -j "$jobs" "ffmpeg$ext" "ffprobe$ext"
  cp "ffmpeg$ext" "ffprobe$ext" "$work/bin/"
) > ffmpeg-build.log 2>&1 || { tail -80 ffmpeg-build.log; exit 1; }

cp ffmpeg-9.1/COPYING.LGPLv2.1 licenses/FFmpeg.txt
cp lame-3.100/COPYING licenses/LAME.txt
