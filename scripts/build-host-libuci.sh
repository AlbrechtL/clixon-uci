#!/bin/sh
# Builds libuci (and libubox, which it needs) for the host, so the "uci"
# crate can be tested without OpenWrt:
#
#   scripts/build-host-libuci.sh build/host
#   UCI_DIR=$PWD/build/host LD_LIBRARY_PATH=$PWD/build/host/lib \
#       cargo test -p uci
#
# Sources are cloned from git.openwrt.org at the revisions below, the ones
# OpenWrt main uses at the time of writing. libubox needs json-c; to use an
# existing host libubox instead, e.g. that of an OpenWrt build tree, set
# LIBUBOX_PREFIX (with include/ and lib/), e.g. to openwrt/staging_dir/host.
set -eu

PREFIX=$(mkdir -p "${1:?usage: $0 PREFIX}" && cd "$1" && pwd)
LIBUBOX_REV=${LIBUBOX_REV:-81563384}
UCI_REV=${UCI_REV:-66127cd7}
SRC=$PREFIX/src
mkdir -p "$SRC"

fetch() {
	if [ ! -d "$SRC/$1" ]; then
		git clone --quiet "https://git.openwrt.org/project/$1.git" "$SRC/$1"
	fi
	git -C "$SRC/$1" checkout --quiet "$2"
}

build() {
	name=$1
	shift
	cmake -S "$SRC/$name" -B "$SRC/$name/build" -DCMAKE_INSTALL_PREFIX="$PREFIX" \
		-DCMAKE_PREFIX_PATH="$PREFIX" -DCMAKE_C_FLAGS="-I$PREFIX/include" \
		-DCMAKE_SHARED_LINKER_FLAGS="-L$PREFIX/lib" -DCMAKE_EXE_LINKER_FLAGS="-L$PREFIX/lib" \
		-DBUILD_LUA=OFF -DBUILD_EXAMPLES=OFF -DBUILD_TESTS=OFF "$@" >/dev/null
	cmake --build "$SRC/$name/build" -j >/dev/null
	cmake --install "$SRC/$name/build" >/dev/null
}

if [ -n "${LIBUBOX_PREFIX:-}" ]; then
	mkdir -p "$PREFIX/include" "$PREFIX/lib"
	cp -r "$LIBUBOX_PREFIX/include/libubox" "$PREFIX/include/"
	cp -P "$LIBUBOX_PREFIX"/lib/libubox.so* "$PREFIX/lib/"
else
	fetch libubox "$LIBUBOX_REV"
	build libubox
fi
fetch uci "$UCI_REV"
build uci

echo "libuci installed in $PREFIX"
