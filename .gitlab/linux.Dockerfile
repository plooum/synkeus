# Image de compilation Linux de la CI GitLab : Ubuntu 24.04 comme sur GitHub
# (les paquets restent compatibles avec la même glibc), Rust et Node.
#   podman build -t synkeus-linux -f .gitlab/linux.Dockerfile .
FROM ubuntu:24.04
ENV DEBIAN_FRONTEND=noninteractive \
    RUSTUP_HOME=/usr/local/rustup CARGO_HOME=/usr/local/cargo \
    PATH=/usr/local/cargo/bin:/usr/local/node/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
    APPIMAGE_EXTRACT_AND_RUN=1
COPY .github/scripts/linux-deps.sh /tmp/linux-deps.sh
RUN apt-get update \
    && apt-get install -y --no-install-recommends sudo ca-certificates curl git xz-utils build-essential cmake pkg-config \
        rpm xdg-utils xvfb xterm \
    && bash /tmp/linux-deps.sh \
    && rm -rf /var/lib/apt/lists/*
RUN curl -fsSL https://sh.rustup.rs | sh -s -- -y --no-modify-path --profile minimal -c clippy -c rustfmt
RUN set -e; base=https://nodejs.org/dist/latest-v24.x; cd /tmp; \
    curl -fsSL $base/SHASUMS256.txt -o sums; f=$(grep -o 'node-v.*-linux-x64.tar.xz' sums); \
    curl -fsSLO $base/$f; grep " $f\$" sums | sha256sum -c -; \
    mkdir /usr/local/node; tar xJf $f -C /usr/local/node --strip-components=1; rm $f sums
