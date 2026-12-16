# Development container: cligen and clixon at the revisions the OpenWrt
# feed (openwrt-netconf-feed) builds, libubox and libuci from OpenWrt, and
# Rust. Runs clixon_backend with the plugin against a UCI directory, for the
# tests in tests/dev. Built and run by dev/container.sh.
FROM rust:1.94.1-bookworm

ARG CLIGEN_REV=e43397cd5c951de85a22620122c02078a05babcd
ARG CLIXON_REV=62a901b1c6215703a7c37e1ff4d51a155587af7d
ARG LIBUBOX_REV=81563384
ARG UCI_REV=66127cd7

RUN apt-get update \
    && apt-get install -y --no-install-recommends bison flex libssl-dev jq procps \
       cmake libjson-c-dev python3-pytest python3-requests curl \
    && rm -rf /var/lib/apt/lists/*

RUN git clone https://github.com/clicon/cligen.git /tmp/cligen \
    && git -C /tmp/cligen checkout -q "$CLIGEN_REV" \
    && cd /tmp/cligen && echo 7.8.0 > .version && ./configure && make -j"$(nproc)" && make install \
    && git clone https://github.com/clicon/clixon.git /tmp/clixon \
    && git -C /tmp/clixon checkout -q "$CLIXON_REV" \
    && cd /tmp/clixon && echo 7.8.0 > .version \
    && ./configure --with-restconf=native --disable-nghttp2 \
    && make -j"$(nproc)" && make install && ldconfig \
    && rm -rf /tmp/cligen /tmp/clixon

RUN git clone https://git.openwrt.org/project/libubox.git /tmp/libubox \
    && git -C /tmp/libubox checkout -q "$LIBUBOX_REV" \
    && cmake -S /tmp/libubox -B /tmp/libubox/build -DBUILD_LUA=OFF -DBUILD_EXAMPLES=OFF \
    && cmake --build /tmp/libubox/build -j && cmake --install /tmp/libubox/build \
    && git clone https://git.openwrt.org/project/uci.git /tmp/uci \
    && git -C /tmp/uci checkout -q "$UCI_REV" \
    && cmake -S /tmp/uci -B /tmp/uci/build -DBUILD_LUA=OFF \
    && cmake --build /tmp/uci/build -j && cmake --install /tmp/uci/build && ldconfig \
    && rm -rf /tmp/libubox /tmp/uci

RUN groupadd --system clicon && useradd --system --no-create-home --gid clicon clicon \
    && rustup component add rustfmt clippy
