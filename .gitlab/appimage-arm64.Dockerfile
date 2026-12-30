# Image ARM64 (émulée par qemu sur la machine du runner) qui assemble
# l'AppImage : linuxdeploy lance des programmes ARM64, la compilation croisée ne
# suffit pas. Rien n'y est compilé.
#   podman build --platform linux/arm64 -t synkeus-appimage-arm64 -f .gitlab/appimage-arm64.Dockerfile .
FROM docker.io/library/ubuntu:24.04
ENV DEBIAN_FRONTEND=noninteractive APPIMAGE_EXTRACT_AND_RUN=1 \
    RUSTUP_HOME=/usr/local/rustup CARGO_HOME=/usr/local/cargo \
    PATH=/usr/local/cargo/bin:/usr/local/node/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl git xz-utils file patchelf pkg-config xdg-utils binutils desktop-file-utils dpkg-dev \
        libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev \
        libxcb1-dev libxrandr-dev libdbus-1-dev libpipewire-0.3-dev libwayland-dev libegl-dev libgbm-dev \
    && rm -rf /var/lib/apt/lists/*
RUN set -e; base=https://nodejs.org/dist/latest-v24.x; cd /tmp; \
    curl -fsSL $base/SHASUMS256.txt -o sums; f=$(grep -o 'node-v.*-linux-arm64.tar.xz' sums); \
    curl -fsSLO $base/$f; grep " $f\$" sums | sha256sum -c -; \
    mkdir /usr/local/node; tar xJf $f -C /usr/local/node --strip-components=1; rm $f sums
# L'outil de Tauri interroge « cargo metadata », même sans rien compiler.
RUN curl -fsSL https://sh.rustup.rs | sh -s -- -y --no-modify-path --profile minimal && cargo --version
# Les AppImage portent « AI » dans l'en-tête ELF, que qemu ne reconnaît alors
# pas. Tauri efface cette marque de linuxdeploy, mais pas de son greffon : il est
# mis d'avance, corrigé, dans le cache de Tauri.
RUN set -e; d=/root/.cache/tauri/linuxdeploy-plugin-appimage-aarch64; mkdir -p $d; f=$d/linuxdeploy-plugin-appimage.AppImage; \
    curl -fsSL -o $f https://github.com/linuxdeploy/linuxdeploy-plugin-appimage/releases/download/continuous/linuxdeploy-plugin-appimage-aarch64.AppImage; \
    dd if=/dev/zero of=$f bs=1 count=3 seek=8 conv=notrunc; chmod 755 $f; $f --plugin-api-version
