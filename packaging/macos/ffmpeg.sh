#!/bin/bash
# Builds ffmpeg and ffprobe for the processor of this Mac, with x264 and x265 (8 and 10 bit) inside.
# ffmpeg.sh <output folder>      needs: nasm (Intel only), pkg-config, cmake 3.x
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
source "$here/versions.sh"
mkdir -p "$1"; out=$(cd "$1" && pwd)
work=$(mktemp -d); pre=$work/prefix; jobs=$(sysctl -n hw.ncpu)
mkdir -p "$pre/lib/pkgconfig"
cd "$work"

get() { # folder url commit
  git init -q "$1"
  git -C "$1" fetch -q --depth 1 "$2" "$3"
  git -C "$1" checkout -q FETCH_HEAD
}
get x264 "$X264_URL" "$X264_COMMIT"
get x265 "$X265_URL" "$X265_COMMIT"
get ffmpeg "$FFMPEG_URL" "$FFMPEG_COMMIT"

(cd x264 && ./configure --prefix="$pre" --enable-static --disable-cli --enable-pic && make -j"$jobs" && make install)

common=(-DCMAKE_BUILD_TYPE=Release -DENABLE_SHARED=OFF -DENABLE_CLI=OFF "-DCMAKE_OSX_DEPLOYMENT_TARGET=$MACOSX_DEPLOYMENT_TARGET" "-DCMAKE_INSTALL_PREFIX=$pre")
cmake -S x265/source -B x265-10 "${common[@]}" -DHIGH_BIT_DEPTH=ON -DEXPORT_C_API=OFF
cmake --build x265-10 -j "$jobs"
mkdir x265-8
cp x265-10/libx265.a x265-8/libx265_main10.a
cmake -S x265/source -B x265-8 "${common[@]}" -DEXTRA_LIB=x265_main10.a -DEXTRA_LINK_FLAGS=-L. -DLINKED_10BIT=ON
cmake --build x265-8 -j "$jobs"
cmake --install x265-8
libtool -static -o "$pre/lib/libx265.a" x265-8/libx265.a x265-10/libx265.a 2>/dev/null
# x265 writes its own only when the git tag is there, and that one names the 10 bit part separately.
cat > "$pre/lib/pkgconfig/x265.pc" <<T
Name: x265
Description: H.265 encoder
Version: $X265_VERSION
Libs: -L$pre/lib -lx265 -lc++
Cflags: -I$pre/include
T

cd ffmpeg
export PKG_CONFIG_LIBDIR=$pre/lib/pkgconfig
./configure --prefix="$pre" --pkg-config-flags=--static --extra-cflags="-I$pre/include" --extra-ldflags="-L$pre/lib" \
  --enable-gpl --enable-libx264 --enable-libx265 --disable-autodetect --enable-zlib --enable-videotoolbox --enable-audiotoolbox \
  --disable-network --disable-shared --enable-static --disable-doc --disable-debug --disable-ffplay || { tail -40 ffbuild/config.log; exit 1; }
make -j"$jobs" ffmpeg ffprobe
cp ffmpeg ffprobe "$out/"
