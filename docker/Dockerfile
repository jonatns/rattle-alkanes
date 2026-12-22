# Canonical Rattle Alkanes build, proof and preflight toolchain (multi-arch: amd64, arm64).
# Build from the repository root:
#   docker build -f docker/Dockerfile -t rattle-alkanes .
# Run against a checkout:
#   docker run --rm -it -v "$PWD:/project" rattle-alkanes
#   docker run --rm --network=none -e CARGO_TARGET_DIR=/tmp/build -v "$PWD:/project:ro" rattle-alkanes node tools/mainnet-preflight.mjs
FROM node:24-trixie-slim AS node

FROM rust:1.91-slim-trixie
COPY --from=node /usr/local/bin/node /usr/local/bin/node
COPY --from=node /usr/local/lib/node_modules /usr/local/lib/node_modules
RUN ln -s ../lib/node_modules/npm/bin/npm-cli.js /usr/local/bin/npm \
    && ln -s ../lib/node_modules/npm/bin/npx-cli.js /usr/local/bin/npx \
    && apt-get update && apt-get install -y --no-install-recommends \
        bash ca-certificates z3 \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /opt/rattle-alkanes
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY contracts/token/src ./contracts/token/src
COPY contracts/amm/src ./contracts/amm/src
RUN cargo install --locked --path crates/rattle-alkanes-cli \
    && rm -rf /opt/rattle-alkanes \
    && ra --version && node --version && z3 --version

WORKDIR /project
CMD ["bash"]
