#!/bin/sh
# Builds the dev container (once) and runs a command in it, with this
# checkout at /src. Without a command: a shell.
#
#   dev/container.sh cargo test --workspace
#   dev/container.sh python3 -m pytest tests/dev
set -eu
cd "$(dirname "$0")/.."
IMAGE=clixon-uci-dev
docker build -q -t "$IMAGE" dev >/dev/null
if [ -t 0 ]; then TTY=-it; else TTY=-i; fi
exec docker run --rm $TTY -v "$PWD:/src" -w /src \
    -v clixon-uci-cargo:/usr/local/cargo/registry \
    -e CARGO_TARGET_DIR=/src/target/dev \
    -e CLIXON_LIB_DIR=/usr/local/lib -e UCI_DIR=/usr/local \
    "$IMAGE" "${@:-bash}"
