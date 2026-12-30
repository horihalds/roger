# syntax=docker/dockerfile:1

# Base images are pinned by digest (see docs/DEPENDENCIES.md).

# Fetch the application source from GitHub so a deployment directory only needs
# this Containerfile and docker-compose.yml (no local source tree required).
# Override ROGER_REPO_URL/ROGER_REF at build time to pin a different commit/tag.
FROM docker.io/library/rust:1.100.1-trixie@sha256:d8efef4176c256ac3b3a94cb964ce570e37906df5a818b4e8a0993a886b5932f AS source
ARG ROGER_REPO_URL=https://github.com/horihalds/roger.git
ARG ROGER_REF=main
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates git \
    && rm -rf /var/lib/apt/lists/*
RUN git init /src \
    && git -C /src remote add origin "${ROGER_REPO_URL}" \
    && git -C /src fetch --depth 1 origin "${ROGER_REF}" \
    && git -C /src checkout --detach FETCH_HEAD

FROM source AS rust-build
WORKDIR /src
RUN cargo build --locked --release --package voice-server --bin voice-server

FROM docker.io/library/node:26.15.1-trixie-slim@sha256:a74d637856659a6f5bb7e8e815a0c9c0be1901711ae0d0279c1e8a53e8d0c27e AS node-build
WORKDIR /app
COPY --from=source /src/package.json /src/package-lock.json /src/tsconfig.json ./
COPY --from=source /src/apps/server/package.json apps/server/package.json
COPY --from=source /src/apps/desktop/package.json apps/desktop/package.json
COPY --from=source /src/packages/protocol/package.json packages/protocol/package.json
RUN npm ci --ignore-scripts --workspace apps/server --workspace packages/protocol --include-workspace-root
COPY --from=source /src/apps/server/src apps/server/src
COPY --from=source /src/apps/server/migrations apps/server/migrations
COPY --from=source /src/packages/protocol/src packages/protocol/src
RUN npx tsc --noEmit -p tsconfig.json
RUN npm prune --omit=dev --ignore-scripts --workspace apps/server --workspace packages/protocol --include-workspace-root \
    && rm -rf node_modules/@types node_modules/@typescript

FROM docker.io/library/node:26.15.1-trixie-slim@sha256:a74d637856659a6f5bb7e8e815a0c9c0be1901711ae0d0279c1e8a53e8d0c27e AS backend
WORKDIR /app
ENV NODE_ENV=production
ENV DATA_DIR=/data
COPY --from=node-build --chown=node:node /app/package.json /app/package.json
COPY --from=node-build --chown=node:node /app/apps/server/package.json /app/apps/server/package.json
COPY --from=node-build --chown=node:node /app/apps/server/src /app/apps/server/src
COPY --from=node-build --chown=node:node /app/apps/server/migrations /app/apps/server/migrations
COPY --from=node-build --chown=node:node /app/node_modules /app/node_modules
COPY --from=node-build --chown=node:node /app/packages/protocol/package.json /app/packages/protocol/package.json
COPY --from=node-build --chown=node:node /app/packages/protocol/src /app/packages/protocol/src
RUN mkdir -p /data/uploads && chown -R node:node /data
USER node
EXPOSE 8443/tcp
CMD ["node", "apps/server/src/main.ts"]

FROM docker.io/library/debian:trixie-slim@sha256:faa19aad47c2bab02ff384beff2e98af8a452d6a089015a639b502e123d48979 AS voice-server
COPY --from=rust-build /src/target/release/voice-server /usr/local/bin/voice-server
USER 65534:65534
EXPOSE 40000/udp
CMD ["/usr/local/bin/voice-server"]
