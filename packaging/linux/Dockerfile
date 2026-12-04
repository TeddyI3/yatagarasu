# Build environment for the Linux packages.
# Ubuntu 22.04 (glibc 2.35, WebKitGTK 4.1): packages built here also work on
# older distributions, not only on rolling ones.
FROM ubuntu:22.04
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
      build-essential ca-certificates curl file git pkg-config xz-utils \
      libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev \
      libssl-dev libxdo-dev libdbus-1-dev \
    && rm -rf /var/lib/apt/lists/*
ARG NODE_VERSION=22.12.0
RUN curl -fsSL "https://nodejs.org/dist/v${NODE_VERSION}/node-v${NODE_VERSION}-linux-x64.tar.xz" \
    | tar -xJ -C /usr/local --strip-components=1
RUN curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable
# linuxdeploy (AppImage) runs without FUSE; NO_STRIP skips linuxdeploy's strip,
# too old for libraries built with recent toolchains
ENV PATH=/root/.cargo/bin:$PATH \
    APPIMAGE_EXTRACT_AND_RUN=1 \
    NO_STRIP=true \
    CARGO_TARGET_DIR=/target
WORKDIR /src
