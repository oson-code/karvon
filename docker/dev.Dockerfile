# Development toolchain for Karvon: Rust, Node, Tauri libraries, and what the core needs to build.
FROM node:26-trixie-slim

RUN apt-get update && apt-get install -y --no-install-recommends \
      build-essential ca-certificates clang cmake curl file git jq libclang-dev \
      ninja-build pkg-config protobuf-compiler python3 unzip wget xz-utils \
      libayatana-appindicator3-dev libgtk-3-dev librsvg2-dev libssl-dev \
      libwebkit2gtk-4.1-dev libxdo-dev \
      dbus dbus-x11 fonts-dejavu-core imagemagick iproute2 iputils-ping \
      librsvg2-bin webkit2gtk-driver xauth xvfb \
    && rm -rf /var/lib/apt/lists/*

ENV RUSTUP_HOME=/opt/rustup RUST_VERSION=1.99.1
# rustup and cargo binaries live outside CARGO_HOME, which is a mounted cache.
RUN curl -sSf https://sh.rustup.rs | CARGO_HOME=/opt/cargo sh -s -- -y --no-modify-path \
      --profile minimal --default-toolchain "$RUST_VERSION" \
      --component clippy,rustfmt --target wasm32-wasip2 \
    && chmod -R a+rX /opt/rustup /opt/cargo
ENV PATH=/opt/cargo/bin:$PATH

# Plugins: llvm-ar builds their C parts, and wasmtime runs their WebAssembly tests.
RUN apt-get update && apt-get install -y --no-install-recommends llvm \
    && rm -rf /var/lib/apt/lists/*
ENV WASMTIME_VERSION=52.0.1
RUN curl -sSfL "https://github.com/bytecodealliance/wasmtime/releases/download/v${WASMTIME_VERSION}/wasmtime-v${WASMTIME_VERSION}-$(uname -m)-linux.tar.xz" \
    | tar -xJ -C /usr/local/bin --strip-components=1 --wildcards '*/wasmtime'

# scripts/proofs/system-proxy.sh changes the proxy the way GNOME and KDE do.
RUN apt-get update && apt-get install -y --no-install-recommends \
      gsettings-desktop-schemas libglib2.0-bin libkf6config-bin \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /work
