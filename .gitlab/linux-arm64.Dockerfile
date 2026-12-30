# Image de compilation croisée de la CI GitLab : l'application Linux ARM64 est
# compilée sur x86_64, avec les bibliothèques ARM64 d'Ubuntu 24.04. Rust et Node
# viennent de l'image Linux.
#   podman build -t synkeus-linux-arm64 -f .gitlab/linux-arm64.Dockerfile .
FROM ubuntu:24.04
ENV DEBIAN_FRONTEND=noninteractive \
    RUSTUP_HOME=/usr/local/rustup CARGO_HOME=/usr/local/cargo \
    PATH=/usr/local/cargo/bin:/usr/local/node/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
# Les paquets ARM64 d'Ubuntu ont leur propre serveur.
RUN sed -i 's/^Types: deb$/&\nArchitectures: amd64/' /etc/apt/sources.list.d/ubuntu.sources \
    && printf 'Types: deb\nArchitectures: arm64\nURIs: http://ports.ubuntu.com/ubuntu-ports/\nSuites: noble noble-updates noble-security\nComponents: main universe\nSigned-By: /usr/share/keyrings/ubuntu-archive-keyring.gpg\n' \
        > /etc/apt/sources.list.d/arm64.sources \
    && dpkg --add-architecture arm64 \
    && apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl git xz-utils build-essential cmake pkg-config clang file \
        gcc-aarch64-linux-gnu g++-aarch64-linux-gnu \
        libwebkit2gtk-4.1-dev:arm64 libayatana-appindicator3-dev:arm64 librsvg2-dev:arm64 libxdo-dev:arm64 libssl-dev:arm64 \
        libxcb1-dev:arm64 libxrandr-dev:arm64 libdbus-1-dev:arm64 libpipewire-0.3-dev:arm64 libwayland-dev:arm64 \
        libegl-dev:arm64 libgbm-dev:arm64 \
    && rm -rf /var/lib/apt/lists/*
COPY --from=localhost/synkeus-linux:latest /usr/local/rustup /usr/local/rustup
COPY --from=localhost/synkeus-linux:latest /usr/local/cargo /usr/local/cargo
COPY --from=localhost/synkeus-linux:latest /usr/local/node /usr/local/node
RUN rustup target add aarch64-unknown-linux-gnu
ENV PKG_CONFIG_ALLOW_CROSS=1 \
    PKG_CONFIG_LIBDIR=/usr/lib/aarch64-linux-gnu/pkgconfig:/usr/share/pkgconfig \
    CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
    CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc \
    CXX_aarch64_unknown_linux_gnu=aarch64-linux-gnu-g++ \
    BINDGEN_EXTRA_CLANG_ARGS_aarch64_unknown_linux_gnu="--target=aarch64-linux-gnu -I/usr/include/aarch64-linux-gnu"
