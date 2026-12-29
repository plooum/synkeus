# Image du serveur relais SynKeus, compilée depuis les sources (l'image publiée
# est faite des mêmes binaires statiques, par deploy/image.sh).
#   docker build -t plooum/synkeus-server .
#   docker run -d --name synkeus -p 8443:8443 -v synkeus-data:/data plooum/synkeus-server
#   docker logs synkeus     # code de première configuration
FROM rust:1-alpine AS build
RUN apk add --no-cache musl-dev perl make cmake
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p synkeus-server && mkdir /data

FROM scratch
COPY --from=build /src/target/release/synkeus-server /synkeus-server
COPY --from=build --chown=10001:10001 /data /data
USER 10001:10001
VOLUME /data
EXPOSE 8443
ENV SYNKEUS_CONFIG=/data/synkeus-server.toml SYNKEUS_DATA_DIR=/data SYNKEUS_SETUP=true
STOPSIGNAL SIGINT
ENTRYPOINT ["/synkeus-server"]
