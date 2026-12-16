#!/bin/sh
# Puts the working tree, uncommitted changes included, into an OpenWrt
# tree's dl/ as the vendor tarball of the clixon-uci package: the source
# with vendor/ and .cargo/config.toml, made by OpenWrt's own
# scripts/gen-cargo-vendor-tarball.sh. The package then builds offline from
# it, as from a release.
#
#   scripts/openwrt-dev-source.sh OPENWRT_DIR
#   make -C OPENWRT_DIR package/clixon-uci/{clean,compile}
#
# The package Makefile must have PKG_HASH:=skip for this. (USE_SOURCE_DIR
# is not used: it would apply to every package built in the same make run.)
set -eu

[ $# -eq 1 ] || { echo "usage: $0 OPENWRT_DIR" >&2; exit 2; }
openwrt=$(cd "$1" && pwd)
src=$(cd "$(dirname "$0")/.." && pwd)

makefile="$openwrt/feeds/netconf/clixon-uci/Makefile"
version=$(sed -n 's/^PKG_VERSION:=//p' "$makefile")
[ -n "$version" ] || { echo "$0: no PKG_VERSION in $makefile" >&2; exit 1; }
name=clixon-uci-$version

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# The tracked and untracked files that are not ignored: what a commit of
# the working tree would hold.
(cd "$src" && git ls-files -z --cached --others --exclude-standard) |
	(cd "$src" && xargs -0 sh -c 'for f; do [ -e "$f" ] && printf "%s\0" "$f"; done' sh) |
	tar -C "$src" --null -T - --transform "s,^,$name/," -czf "$work/$name.tar.gz"

"$openwrt/scripts/gen-cargo-vendor-tarball.sh" archive clixon-uci "$version" \
	--cached-source "$work/$name.tar.gz" \
	--output "$openwrt/dl/$name-vendor.tar.zst" \
	--quiet
echo "$openwrt/dl/$name-vendor.tar.zst"
