# Installs the plugin with its YANG, clixon configuration and CLI spec. The
# plugin is built by cargo; PLUGIN points at the library.
#
#   cargo build --release -p clixon-uci-plugin
#   make install DESTDIR=... PREFIX=/usr SYSCONFDIR=/etc LOCALSTATEDIR=/var
#
# The OpenWrt package (openwrt-netconf-feed) and the dev container both
# install through this.

APP = clixon-uci

PREFIX ?= /usr/local
SYSCONFDIR ?= $(PREFIX)/etc
LIBDIR ?= $(PREFIX)/lib
LIBEXECDIR ?= $(PREFIX)/libexec
DATADIR ?= $(PREFIX)/share
LOCALSTATEDIR ?= $(PREFIX)/var
RUNSTATEDIR ?= $(LOCALSTATEDIR)/run
RESTCONF_PORT ?= 8080
# Loopback only while RESTCONF has no authentication.
RESTCONF_ADDRESS ?= 127.0.0.1

PLUGIN ?= target/release/libclixon_uci_plugin.so
BUILDDIR ?= build

INSTALL ?= install

.PHONY: all install yang check-yang clean

all: $(BUILDDIR)/clixon.xml

$(BUILDDIR)/clixon.xml: clixon/clixon.xml.in Makefile
	mkdir -p $(BUILDDIR)
	sed -e 's|@SYSCONFDIR@|$(SYSCONFDIR)|g' \
	    -e 's|@LIBDIR@|$(LIBDIR)|g' \
	    -e 's|@DATADIR@|$(DATADIR)|g' \
	    -e 's|@RUNSTATEDIR@|$(RUNSTATEDIR)|g' \
	    -e 's|@RESTCONF_PORT@|$(RESTCONF_PORT)|g' \
	    -e 's|@RESTCONF_ADDRESS@|$(RESTCONF_ADDRESS)|g' \
	    $< > $@

install: all
	$(INSTALL) -D -m 0644 $(BUILDDIR)/clixon.xml $(DESTDIR)$(SYSCONFDIR)/clixon/clixon.xml
	$(INSTALL) -D -m 0644 clixon/autocli.xml $(DESTDIR)$(SYSCONFDIR)/clixon/$(APP)/autocli.xml
	$(INSTALL) -D -m 0644 clixon/$(APP)_cli.cli $(DESTDIR)$(LIBDIR)/$(APP)/clispec/$(APP)_cli.cli
	$(INSTALL) -D -m 0644 $(PLUGIN) $(DESTDIR)$(LIBDIR)/$(APP)/backend/$(APP)_backend.so
	$(INSTALL) -D -m 0755 scripts/md5-refresh.sh $(DESTDIR)$(LIBEXECDIR)/$(APP)/md5-refresh
	for f in yang/*.yang; do \
	    $(INSTALL) -D -m 0644 "$$f" "$(DESTDIR)$(DATADIR)/$(APP)/yang/$${f#yang/}" || exit 1; \
	done

# Regenerates the typed modules from yang/spec.
yang:
	tools/gen-typed-yang.py --all

# The typed modules must be what their specs generate, and all must pass
# pyang (PYANG=path/to/pyang).
PYANG ?= pyang
check-yang:
	tools/gen-typed-yang.py --all >/dev/null
	git diff --exit-code yang/
	cd yang && $(PYANG) --strict -p . *.yang

clean:
	rm -rf $(BUILDDIR)
