# OpenWrt x86_64 in QEMU/KVM

`tests/qemu` runs against a real OpenWrt (procd, netifd, fw4, dnsmasq,
rpcd) with clixon-uci installed from its package. `boot.sh` starts the VM;
`tests/lib/vm.py` drives it for pytest.

## Image

An x86_64 `generic` image with these packages:

    clixon-uci clixon-uci-netconf-ssh luci

They come from the [netconf feed](https://github.com/AlbrechtL/openwrt-netconf-feed).
`diffconfig.x86_64` is the configuration of the image the tests were
last run with: x86_64 `generic`, the Rust toolchain (prebuilt, without
kernel Rust), LuCI and the two packages. In an OpenWrt tree with the feed:

    ./scripts/feeds uninstall cligen clixon
    ./scripts/feeds install -a -p netconf
    cp $HOME/src/clixon-uci/qemu/diffconfig.x86_64 .config && make defconfig
    $HOME/src/clixon-uci/scripts/openwrt-dev-source.sh .
    make

The image is `bin/targets/x86/64/openwrt-x86-64-generic-ext4-combined.img.gz`.

## Tests

    OPENWRT_IMAGE=.../openwrt-x86-64-generic-ext4-combined.img.gz \
        python3 -m pytest tests/qemu

Without `OPENWRT_IMAGE` or a usable `/dev/kvm` the tests are skipped.

The VM boots once. After the first boot it is saved (QMP `savevm`), and
every test starts from that snapshot (`loadvm`), which takes about a
second.

## By hand

    qemu/boot.sh IMAGE /tmp/vm          # console on stdio, Ctrl-A X quits
    ssh -p 2222 root@127.0.0.1          # dropbear
    ssh -p 2830 -s root@127.0.0.1 netconf   # NETCONF, key only
    ssh -p 2222 -L 8080:127.0.0.1:8080 root@127.0.0.1   # RESTCONF
