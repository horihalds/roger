# syntax=docker/dockerfile:1

# Base images are pinned by digest (see docs/DEPENDENCIES.md).

FROM docker.io/library/rust:1.100.1-trixie@sha256:d8efef4176c256ac3b3a94cb964ce570e37906df5a818b4e8a0993a886b5932f AS rust-build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY apps/desktop/src-tauri/Cargo.toml apps/desktop/src-tauri/Cargo.toml
COPY apps/desktop/src-tauri/build.rs apps/desktop/src-tauri/build.rs
COPY apps/desktop/src-tauri/src ./apps/desktop/src-tauri/src
RUN cargo build --locked --release --package voice-server --bin voice-server

FROM docker.io/library/node:26.15.1-trixie-slim@sha256:a74d637856659a6f5bb7e8e815a0c9c0be1901711ae0d0279c1e8a53e8d0c27e AS node-build
WORKDIR /app
COPY package.json package-lock.json tsconfig.json ./
COPY apps/server/package.json apps/server/package.json
COPY apps/desktop/package.json apps/desktop/package.json
COPY packages/protocol/package.json packages/protocol/package.json
RUN npm ci --ignore-scripts --workspace apps/server --workspace packages/protocol --include-workspace-root
COPY apps/server/src apps/server/src
COPY apps/server/migrations apps/server/migrations
COPY packages/protocol/src packages/protocol/src
RUN npx tsc --noEmit -p tsconfig.json
RUN npm prune --omit=dev --ignore-scripts --workspace apps/server --workspace packages/protocol --include-workspace-root \
    && rm -rf node_modules/@types node_modules/@typescript

FROM docker.io/library/node:26.15.1-trixie-slim@sha256:a74d637856659a6f5bb7e8e815a0c9c0be1901711ae0d0279c1e8a53e8d0c27e AS backend
RUN apt-get update \
    && apt-get install -y --no-install-recommends openssl \
    && rm -rf /var/lib/apt/lists/*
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
RUN mkdir -p /data/cert /data/uploads && chown -R node:node /data
USER node
EXPOSE 8443/tcp
CMD ["node", "apps/server/src/main.ts"]

FROM docker.io/library/debian:trixie-slim@sha256:faa19aad47c2bab02ff384beff2e98af8a452d6a089015a639b502e123d48979 AS voice-server
COPY --from=rust-build /src/target/release/voice-server /usr/local/bin/voice-server
USER 65534:65534
EXPOSE 40000/udp
CMD ["/usr/local/bin/voice-server"]
