# clixon-uci

> **Disclaimer:** This project was generated with AI (Claude Code) and
> reviewed only in part. Expect bugs; check the code before you rely on it.

NETCONF, RESTCONF and a YANG CLI for OpenWrt, built on
[clixon](https://github.com/clicon/clixon). **UCI stays the only source of
truth.** clixon keeps no configuration of its own:
- A commit writes `/etc/config` through libuci and reloads the changed
  services.
- Changes made with LuCI or `uci` show up in the datastore.

The OpenWrt packages are in
[openwrt-netconf-feed](https://github.com/AlbrechtL/openwrt-netconf-feed).

## Data model

UCI-native YANG, not OpenConfig. OpenConfig cannot express UCI without loss
(netifd's interface/device split, section order, fw4, dnsmasq, ...), and it
has no model at all for most OpenWrt packages.

- **Typed modules** `openwrt-<package>` (`urn:openwrt:yang:<package>`):
  - The top container is the package, and each section type is an
    `ordered-by user` list keyed by `section-name`.
  - A leaf is a UCI option and a leaf-list is a UCI list. Identifiers are
    the UCI names.
  - Options the module does not know, and values that fail their type, are
    kept in `extra-option` / `extra-list` / `extra-section`. Nothing in UCI
    is lost.
  - These packages have one: system, network, firewall, dhcp, dropbear,
    lldpd, rstp and port-mirror. They are generated from `yang/spec`
    (`make yang`).
- **Generic module** `openwrt-uci`:
  `/uci/package[name]/section[name]{type, option, list}`. It covers every
  package in `/etc/config` that has no typed module.

A package appears in exactly one of them.

## How it works

- **Start** (`clixon_backend -s init`): the plugin reads UCI and gives the
  XML to clixon as running.
  - Anonymous sections are named once, at this import, as `<type>_<name>`
    or `<type><n>`. `/var/run/config.md5` is then refreshed, so the rename
    restarts no service.
- **Commit**: diff running against the target, then libuci operations
  (set, delete, add, reorder, rename) and `uci commit` on the changed
  packages, then `reload_config`.
  - Revert and the confirmed-commit timeout write the previous state back
    the same way.
  - The plugin uses its own libuci delta directory. It neither sees nor
    commits what LuCI has staged in `/tmp/.uci`.
- **Changes from outside** (inotify on `/etc/config`): UCI is imported
  again into running.
  - A candidate with pending edits is rebased onto the new state.
  - An edit to something that also changed outside is a conflict. The
    commit is refused until `discard-changes`.

## Layout

| Path | |
|---|---|
| `crates/uci-model` | UCI model, RFC 7951 JSON/XML, diff → UCI operations, naming, rebase (pure, host-tested) |
| `crates/uci` | libuci binding behind the `UciStore` trait |
| `crates/clixon-sys`, `crates/clixon-plugin` | clixon FFI and plugin framework, copied from clixon-switch-rs d7635ef and extended |
| `crates/clixon-uci-plugin` | the backend plugin (cdylib) |
| `yang/` | `openwrt-uci`, the typed modules and their specs |
| `clixon/` | `clixon.xml.in`, autocli and CLI spec |
| `tools/gen-typed-yang.py` | spec → YANG |
| `dev/` | dev container: clixon 7.8 and libuci on Debian |
| `qemu/` | OpenWrt x86_64 in QEMU/KVM for the device tests |
| `tests/` | pytest: `dev` (container), `qemu` (VM) |

## Development

    cargo test                                   # uci-model, on the host
    dev/container.sh cargo test --workspace      # everything, with libuci and clixon
    dev/container.sh sh -c 'cd tests && python3 -m pytest dev'

On OpenWrt, see [qemu/README.md](qemu/README.md):

    scripts/openwrt-dev-source.sh ~/src/openwrt   # working tree → dl/ vendor tarball
    make -C ~/src/openwrt package/clixon-uci/{clean,compile}
    OPENWRT_IMAGE=... python3 -m pytest tests/qemu

## Status

Milestone 1, configuration only:
- RESTCONF has no authentication yet. It listens on loopback only.
- NACM is off. Reach NETCONF through the `clixon-uci-netconf-ssh` package
  (sshd on port 830).
- Planned next: state data, RPCs (reboot, sysupgrade, ...), RESTCONF with
  TLS and authentication, and NACM.

## License

Apache-2.0
