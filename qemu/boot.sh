#!/bin/sh
# Boots an OpenWrt x86_64 image in QEMU with KVM, for the tests in
# tests/qemu and by hand.
#
#   qemu/boot.sh [-d] [-k] IMAGE WORKDIR
#
# IMAGE    openwrt-x86-64-generic-ext4-combined.img, or the .img.gz
# WORKDIR  takes base.img (the unpacked image), overlay.qcow2 (all writes
#          go here, the image stays clean), console.log, qmp.sock, qemu.pid
# -d       run in the background, the serial console to WORKDIR/console.log;
#          otherwise the console is on stdio (Ctrl-A X quits)
# -k       keep WORKDIR/overlay.qcow2 from a previous boot; otherwise the
#          VM starts from the factory state
#
# The overlay is qcow2, so QMP "savevm"/"loadvm" work: the tests take a
# snapshot after the first boot and go back to it before every test.
#
# Network: eth0 is the LAN (br-lan, 192.168.1.1) on a QEMU user network;
# eth1 is the WAN. These ports of the LAN address are forwarded to the
# host's loopback:
#   SSH_PORT      (default 2222) -> 22   dropbear
#   NETCONF_PORT  (default 2830) -> 830  NETCONF over SSH
#   HTTP_PORT     (default 8880) -> 80   LuCI
# QMP_SOCKET (default WORKDIR/qmp.sock) must be shorter than 108 bytes, the
# limit of a unix socket path.
# RESTCONF listens on the VM's loopback in milestone 1; the tests reach it
# through an SSH tunnel.
set -eu

daemon=0
keep=0
while getopts dk opt; do
	case $opt in
	d) daemon=1 ;;
	k) keep=1 ;;
	*) sed -n '2,/^set -eu/p' "$0" | sed '$d; s/^# \{0,1\}//'; exit 2 ;;
	esac
done
shift $((OPTIND - 1))
[ $# -eq 2 ] || { echo "usage: $0 [-d] [-k] IMAGE WORKDIR" >&2; exit 2; }
image=$1
work=$2

SSH_PORT=${SSH_PORT:-2222}
NETCONF_PORT=${NETCONF_PORT:-2830}
HTTP_PORT=${HTTP_PORT:-8880}
MEMORY=${MEMORY:-256}
QMP_SOCKET=${QMP_SOCKET:-}

[ -r /dev/kvm ] && [ -w /dev/kvm ] || { echo "$0: /dev/kvm is not usable" >&2; exit 3; }

mkdir -p "$work"
work=$(cd "$work" && pwd)
qmp=${QMP_SOCKET:-$work/qmp.sock}
[ ${#qmp} -lt 108 ] || { echo "$0: $qmp: too long for a unix socket, set QMP_SOCKET" >&2; exit 2; }

# The base image is unpacked once per image; the overlay refers to it.
stamp="$work/base.source"
source_id="$(readlink -f "$image") $(stat -c '%s %Y' "$image")"
if [ ! -f "$work/base.img" ] || [ "$(cat "$stamp" 2>/dev/null)" != "$source_id" ]; then
	case $image in
	# OpenWrt pads the image after the gzip stream: gzip warns about
	# trailing garbage and exits with 2.
	*.gz) gzip -dc "$image" > "$work/base.img" 2>/dev/null || [ $? -eq 2 ] ;;
	*) cp "$image" "$work/base.img" ;;
	esac
	echo "$source_id" > "$stamp"
	rm -f "$work/overlay.qcow2"
fi
if [ $keep -eq 0 ] || [ ! -f "$work/overlay.qcow2" ]; then
	rm -f "$work/overlay.qcow2"
	qemu-img create -q -f qcow2 -b "$work/base.img" -F raw "$work/overlay.qcow2"
fi

lan="user,id=lan,net=192.168.1.0/24,host=192.168.1.2"
lan="$lan,hostfwd=tcp:127.0.0.1:$SSH_PORT-192.168.1.1:22"
lan="$lan,hostfwd=tcp:127.0.0.1:$NETCONF_PORT-192.168.1.1:830"
lan="$lan,hostfwd=tcp:127.0.0.1:$HTTP_PORT-192.168.1.1:80"

set -- qemu-system-x86_64 \
	-M pc -enable-kvm -cpu host -smp 2 -m "$MEMORY" \
	-nodefaults -display none \
	-drive "file=$work/overlay.qcow2,format=qcow2,if=virtio" \
	-netdev "$lan" -device virtio-net-pci,netdev=lan,mac=52:54:00:00:00:01 \
	-netdev user,id=wan -device virtio-net-pci,netdev=wan,mac=52:54:00:00:00:02 \
	-qmp "unix:$qmp,server=on,wait=off" \
	-pidfile "$work/qemu.pid"

if [ $daemon -eq 1 ]; then
	rm -f "$work/console.log"
	exec "$@" -serial "file:$work/console.log" -daemonize
fi
exec "$@" -serial mon:stdio
