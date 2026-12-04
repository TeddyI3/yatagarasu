# Build environment for the Linux packages.
# Ubuntu 22.04 (glibc 2.35, WebKitGTK 4.1): packages built here also work on
# older distributions, not only on rolling ones.
# Every download is pinned and checked (AUD-020): the image by digest, Node and
# rustup by SHA-256, the Tauri CLI by the integrity recorded in package-lock.json.
FROM ubuntu:22.04@sha256:b000e69a50ff940390233025e7a337fb8469b509e2334fa4d018ac30f3e18cdb
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
      build-essential ca-certificates curl file git pkg-config xz-utils \
      libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev \
      libssl-dev libxdo-dev libdbus-1-dev \
    && rm -rf /var/lib/apt/lists/*

ARG NODE_VERSION=22.12.0
ARG NODE_SHA256=22982235e1b71fa8850f82edd09cdae7e3f32df1764a9ec298c72d25ef2c164f
RUN curl -fsSLo /tmp/node.tar.xz "https://nodejs.org/dist/v${NODE_VERSION}/node-v${NODE_VERSION}-linux-x64.tar.xz" \
    && echo "${NODE_SHA256}  /tmp/node.tar.xz" | sha256sum -c - \
    && tar -xJf /tmp/node.tar.xz -C /usr/local --strip-components=1 \
    && rm /tmp/node.tar.xz

ARG RUSTUP_VERSION=1.29.3
ARG RUSTUP_SHA256=b1c8cb14e30889e7e2999e6b69e62d9e9b9ffc0f4df8180564d306d9680e6c55
ARG RUST_VERSION=1.100.1
RUN curl -fsSLo /tmp/rustup-init "https://static.rust-lang.org/rustup/archive/${RUSTUP_VERSION}/x86_64-unknown-linux-gnu/rustup-init" \
    && echo "${RUSTUP_SHA256}  /tmp/rustup-init" | sha256sum -c - \
    && chmod +x /tmp/rustup-init \
    && /tmp/rustup-init -y --no-modify-path --profile minimal --default-toolchain "${RUST_VERSION}" \
    && rm /tmp/rustup-init

# Tauri CLI used only to sign, outside the project (its own node_modules are
# never trusted with the key): same version and tarballs as package-lock.json.
ARG TAURI_CLI_VERSION=2.12.6
ARG TAURI_CLI_INTEGRITY=sha512-/cOeQgqq8PBDPODOjjT0YHs4qxKCHcQMWMiBm4rLM3JNr9mZE+PHNKOK4zAkhIUtYMNL/0fweW48VNvzD1AbqA==
ARG TAURI_CLI_NATIVE_INTEGRITY=sha512-ZAb4/CHRma3ErjL2RGfHjITTUBIs4zySf0hIli9BddOtEdSx0ze0hEgxl+HfBVc5OEW/QmbiZ2E2+CkkHc8Pcg==
RUN mkdir /tmp/cli && cd /tmp/cli \
    && npm pack --silent "@tauri-apps/cli@${TAURI_CLI_VERSION}" "@tauri-apps/cli-linux-x64-gnu@${TAURI_CLI_VERSION}" \
    && check() { test "sha512-$(openssl dgst -sha512 -binary "$1" | base64 -w0)" = "$2" || { echo "integrity mismatch: $1" >&2; exit 1; }; } \
    && check "tauri-apps-cli-${TAURI_CLI_VERSION}.tgz" "${TAURI_CLI_INTEGRITY}" \
    && check "tauri-apps-cli-linux-x64-gnu-${TAURI_CLI_VERSION}.tgz" "${TAURI_CLI_NATIVE_INTEGRITY}" \
    && npm install -g --ignore-scripts --omit=optional --no-audit --no-fund \
         "./tauri-apps-cli-linux-x64-gnu-${TAURI_CLI_VERSION}.tgz" "./tauri-apps-cli-${TAURI_CLI_VERSION}.tgz" \
    && cd / && rm -rf /tmp/cli /root/.npm

# linuxdeploy (AppImage) runs without FUSE; NO_STRIP skips linuxdeploy's strip,
# too old for libraries built with recent toolchains
ENV PATH=/root/.cargo/bin:$PATH \
    APPIMAGE_EXTRACT_AND_RUN=1 \
    NO_STRIP=true \
    CARGO_TARGET_DIR=/target
WORKDIR /src
