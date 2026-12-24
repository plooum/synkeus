# Image du serveur relais Synkeus.
#   docker build -t synkeus-server .
#   docker run -d -p 8443:8443 -v synkeus-data:/data synkeus-server
FROM rust:1-bookworm AS build
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p synkeus-server

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --home /data --shell /usr/sbin/nologin synkeus \
    && mkdir /data && chown synkeus /data
COPY --from=build /src/target/release/synkeus-server /usr/local/bin/synkeus-server
USER synkeus
VOLUME /data
EXPOSE 8443
ENV SYNKEUS_DATA_DIR=/data SYNKEUS_LISTEN=0.0.0.0:8443
ENTRYPOINT ["synkeus-server"]
