#!/bin/sh
# In the dev container: builds and installs the plugin (unless --no-build),
# copies the sample UCI configuration (tests/data/config, plus EXTRA_CONFIG
# if set) to $UCI_CONFDIR, and starts clixon_backend and clixon_restconf
# (port 8080) in the background. Logs in /tmp/*.log.
set -eu
UCI_CONFDIR=${UCI_CONFDIR:-/tmp/uci/config}
if [ "${1:-}" != --no-build ]; then
	cargo build --release -p clixon-uci-plugin
	make install PLUGIN=target/dev/release/libclixon_uci_plugin.so BUILDDIR=target/dev/build \
	    PREFIX=/usr/local >/dev/null
fi
mkdir -p /usr/local/var/run
# reload_config stand-in: records that it ran.
cat > /tmp/reload_config <<'EOS'
#!/bin/sh
echo "$(date +%s.%N)" >> /tmp/reloads
EOS
chmod +x /tmp/reload_config
: > /tmp/reloads
pkill -x clixon_restconf 2>/dev/null || true
pkill -x clixon_backend 2>/dev/null || true
sleep 0.5
rm -rf "$UCI_CONFDIR" && mkdir -p "$UCI_CONFDIR"
cp tests/data/config/* "$UCI_CONFDIR/"
if [ -n "${EXTRA_CONFIG:-}" ]; then cp "$EXTRA_CONFIG"/* "$UCI_CONFDIR/"; fi
rm -rf /tmp/.uci
rm -rf /usr/local/var/run/clixon-uci /usr/local/var/run/clixon-uci.sock
export CLIXON_UCI_CONFDIR="$UCI_CONFDIR" CLIXON_UCI_RELOAD=/tmp/reload_config
clixon_backend -f /usr/local/etc/clixon/clixon.xml -F -s init -l f/tmp/backend.log &
for i in $(seq 50); do
	[ -S /usr/local/var/run/clixon-uci.sock ] && break
	sleep 0.1
done
clixon_restconf -f /usr/local/etc/clixon/clixon.xml -l f/tmp/restconf.log &
for i in $(seq 50); do
	curl -s -o /dev/null http://127.0.0.1:8080/restconf/data && break
	sleep 0.1
done
