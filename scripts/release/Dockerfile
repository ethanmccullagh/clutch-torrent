# The build machines for scripts/release-build.sh: `linux` makes the AppImage, `windows` the installer.

# The oldest supported Ubuntu: an AppImage runs on systems with this glibc or newer. Always x86-64
# (release-build.sh sets the platform), as linuxdeploy can't cross-build.
FROM ubuntu:22.04 AS linux
RUN apt-get update && apt-get install -y --no-install-recommends \
    build-essential ca-certificates cmake curl file git libayatana-appindicator3-dev librsvg2-dev \
    libssl-dev libwebkit2gtk-4.1-dev libxdo-dev patchelf pkg-config wget xdg-utils
ENV PATH=/root/.cargo/bin:$PATH
ARG RUST_VERSION TAURI_CLI_VERSION
RUN curl -fsSLO https://static.rust-lang.org/rustup/dist/$(uname -m)-unknown-linux-gnu/rustup-init \
    && chmod +x rustup-init && ./rustup-init -y --profile minimal --default-toolchain $RUST_VERSION
RUN curl -fsSL https://github.com/tauri-apps/tauri/releases/download/tauri-cli-v$TAURI_CLI_VERSION/cargo-tauri-x86_64-unknown-linux-gnu.tgz \
    | tar -xz -C /root/.cargo/bin cargo-tauri
# Tauri downloads this itself, but the AppImage mark in its header (zeroed here) stops it from
# running under the x86 emulation of an Apple Silicon Mac. Tauri does the same for linuxdeploy.
RUN dir=/root/.cache/tauri/linuxdeploy-plugin-appimage-x86_64 && mkdir -p $dir \
    && curl -fsSL -o $dir/linuxdeploy-plugin-appimage.AppImage https://github.com/linuxdeploy/linuxdeploy-plugin-appimage/releases/download/continuous/linuxdeploy-plugin-appimage-x86_64.AppImage \
    && dd if=/dev/zero of=$dir/linuxdeploy-plugin-appimage.AppImage bs=1 seek=8 count=3 conv=notrunc \
    && chmod +x $dir/linuxdeploy-plugin-appimage.AppImage

# Microsoft's libraries and headers; using cargo-xwin accepts their licence. A stage of its own, so
# that a new Rust version doesn't unpack them again (that takes up to 20 minutes).
FROM ubuntu:24.04 AS windows-sdk
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl
ARG CARGO_XWIN_VERSION=0.25.0
RUN curl -fsSL https://github.com/rust-cross/cargo-xwin/releases/download/v$CARGO_XWIN_VERSION/cargo-xwin-v$CARGO_XWIN_VERSION.$(uname -m)-unknown-linux-musl.tar.gz \
    | tar -xz -C /usr/local/bin cargo-xwin
RUN XWIN_ARCH=x86_64 XWIN_CACHE_DIR=/xwin cargo-xwin xwin cache xwin

# Cross-compiles, so it runs at full speed on an Apple Silicon Mac too.
FROM ubuntu:24.04 AS windows
RUN apt-get update && apt-get install -y --no-install-recommends \
    build-essential ca-certificates clang cmake curl git lld llvm nasm ninja-build nsis
ENV PATH=/root/.cargo/bin:$PATH XWIN_ARCH=x86_64 XWIN_CACHE_DIR=/xwin
ARG RUST_VERSION TAURI_CLI_VERSION
RUN curl -fsSLO https://static.rust-lang.org/rustup/dist/$(uname -m)-unknown-linux-gnu/rustup-init \
    && chmod +x rustup-init && ./rustup-init -y --profile minimal --default-toolchain $RUST_VERSION \
    --target x86_64-pc-windows-msvc
RUN curl -fsSL https://github.com/tauri-apps/tauri/releases/download/tauri-cli-v$TAURI_CLI_VERSION/cargo-tauri-$(uname -m)-unknown-linux-gnu.tgz \
    | tar -xz -C /root/.cargo/bin cargo-tauri
COPY --from=windows-sdk /usr/local/bin/cargo-xwin /root/.cargo/bin/
COPY --from=windows-sdk /xwin /xwin
