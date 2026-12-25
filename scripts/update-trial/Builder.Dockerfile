# The oldest system the Linux packages are for (as .github/workflows/release.yml), with what builds them.
FROM ubuntu:22.04
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update -qq && apt-get install -y -qq --no-install-recommends build-essential curl ca-certificates git file rsync python3 xz-utils squashfs-tools pkg-config \
  libasound2-dev libfontconfig1-dev libfreetype-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-dev libx11-xcb-dev libxcb1-dev libgl1-mesa-dev clang cmake \
  libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libssl-dev libxdo-dev patchelf xdg-utils fuse libfuse2 > /dev/null
ENV RUSTUP_HOME=/opt/rust CARGO_HOME=/opt/cargo PATH=/opt/cargo/bin:/opt/node/bin:/usr/local/bin:/usr/bin:/bin
RUN curl -fsSL --retry 5 -m 60 https://sh.rustup.rs -o /tmp/r.sh && sh /tmp/r.sh -y --profile minimal > /dev/null 2>&1 \
 && mkdir -p /opt/node && a=$([ $(uname -m) = aarch64 ] && echo arm64 || echo x64) && curl -fsSL --retry 5 https://nodejs.org/dist/v22.12.0/node-v22.12.0-linux-$a.tar.xz | tar xJ -C /opt/node --strip-components 1 \
 && npm i -g --silent @tauri-apps/cli@2.12.6
