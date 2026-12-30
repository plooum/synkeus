#!/bin/sh
# Fabrique l'image Docker du serveur à partir de ses binaires statiques, pour
# x86_64 et ARM64, sans rien compiler.
#
#   sh deploy/image.sh <dossier des paquets> <version> <image>...
#
# Le dossier contient les archives musl du serveur. S'il contient aussi un
# catalogue signé (version.json, voir signer-paquets.sh), les applications qu'il
# liste entrent dans l'image : le serveur les propose sans autre dépôt.
#
# Chaque image porte deux étiquettes : la version, et « latest » que suivent les
# serveurs installés. Avec PUBLIER=1, elles partent vers leur registre (docker
# login d'abord) ; sinon l'image reste sur cet ordinateur.
set -eu

[ $# -ge 3 ] || { sed -n '2,14p' "$0" >&2; exit 2; }
archives=$1 version=$2
shift 2
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

platforms=
for pair in x86_64:amd64 aarch64:arm64; do
  name=synkeus-server-$version-${pair%:*}-unknown-linux-musl
  [ -f "$archives/$name.tar.gz" ] || { echo "Absent : $name.tar.gz" >&2; continue; }
  mkdir "$tmp/${pair#*:}"
  tar xzf "$archives/$name.tar.gz" -C "$tmp/${pair#*:}" --strip-components=1 "$name/synkeus-server"
  platforms=$platforms,linux/${pair#*:}
done
[ -n "$platforms" ] || { echo "Aucune archive du serveur $version dans $archives" >&2; exit 1; }

mkdir "$tmp/data" "$tmp/paquets"
if [ -f "$archives/version.json" ]; then
  # Le catalogue est un texte JSON dans du JSON : \"name\":\"…\".
  grep -oE 'name\\":\\"[A-Za-z0-9._-]+' "$archives/version.json" | sed 's/.*"//' >"$tmp/liste"
  grep -qF "\\\"version\\\":\\\"$version\\\"" "$archives/version.json" \
    || { echo "version.json n'est pas celui de la version $version" >&2; exit 1; }
  while read -r name; do cp "$archives/$name" "$tmp/paquets/"; done <"$tmp/liste"
  cp "$archives/version.json" "$tmp/paquets/"
  chmod 644 "$tmp/paquets"/*
  echo "$(wc -l <"$tmp/liste") applications dans l'image"
else
  echo "Pas de version.json : image sans les applications" >&2
fi
cat >"$tmp/Dockerfile" <<'EOF'
FROM scratch
ARG TARGETARCH
# Les applications d'abord : la même couche sert aux deux types de processeur.
COPY paquets /paquets
COPY --chmod=755 $TARGETARCH/synkeus-server /synkeus-server
# Tout est dans /data ; le serveur n'a aucun droit d'administration.
COPY --chown=10001:10001 data /data
USER 10001:10001
VOLUME /data
EXPOSE 8443
ENV SYNKEUS_CONFIG=/data/synkeus-server.toml SYNKEUS_DATA_DIR=/data SYNKEUS_SETUP=true SYNKEUS_PACKAGES_DIR=/paquets
STOPSIGNAL SIGINT
ENTRYPOINT ["/synkeus-server"]
EOF
output=--load
[ "${PUBLIER:-}" != 1 ] || output=--push
for image; do set -- "$@" -t "$image:$version" -t "$image:latest"; shift; done
docker buildx build "$tmp" --platform "${platforms#,}" --provenance=false "$output" \
  --label org.opencontainers.image.source=https://github.com/plooum/synkeus \
  --label org.opencontainers.image.licenses=AGPL-3.0-or-later \
  --label org.opencontainers.image.version="$version" "$@"
