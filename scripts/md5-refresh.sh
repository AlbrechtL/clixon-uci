#!/bin/sh
# Records the current content of UCI packages in reload_config's checksums
# (/var/run/config.md5), so that the next reload_config does not restart
# their services. clixon-uci runs it after naming anonymous sections, which
# changes "uci show" but not the configuration.
#
#   md5-refresh PACKAGE...
MD5FILE=/var/run/config.md5
CHECK=/var/run/config.check

[ -f "$MD5FILE" ] || exit 0
mkdir -p "$CHECK"
for p in "$@"; do
	uci show "$p" > "$CHECK/$p" 2>/dev/null || continue
	sum=$(md5sum "$CHECK/$p")
	grep -v " $CHECK/$p\$" "$MD5FILE" > "$MD5FILE.new"
	echo "$sum" >> "$MD5FILE.new"
	mv "$MD5FILE.new" "$MD5FILE"
	rm -f "$CHECK/$p"
done
