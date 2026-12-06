# syntax=docker/dockerfile:1
#
# The webmail's image: mailmind-server and the page it serves, as a customer's install runs them beside Stalwart
# (deploy/compose.yaml, docs/installing.md). Built from the repo's root:
#
#   docker build -f deploy/Dockerfile -t mailmind-server .
#
# The build sees only core/ and web/ (Dockerfile.dockerignore), never the data a developer keeps in the repo's root.
# Each base image is pinned by its digest; a change of one is a commit of its own.

# The page, as `just build-web` builds it.
FROM node:26-trixie-slim@sha256:0266f6c9d930c7e62881a56f737231ea23fc02b0e96703da0784a09032f71389 AS page
WORKDIR /src/web
COPY web/package.json web/package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY web/ ./
RUN npx vite build

# The server, as `just run` builds it. SQLCipher's OpenSSL is built from source off Apple systems, which takes perl
# and make. RUSTUP_TOOLCHAIN names the toolchain core/rust-toolchain.toml pins, without the Apple and browser targets
# that file adds, which this build never uses.
FROM rust:1.99.1-slim-trixie@sha256:f6c4a35d21dbb3c89d7a8d056c193e94fc09037f2b58dd858b09c39a47dd02d7 AS server
RUN apt-get update \
 && apt-get install -y --no-install-recommends perl make \
 && rm -rf /var/lib/apt/lists/*
ENV RUSTUP_TOOLCHAIN=1.99.1 CARGO_INCREMENTAL=0
WORKDIR /src
COPY core/ core/
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/core/target \
    cargo build --locked --release --manifest-path core/Cargo.toml -p mm-server \
 && cp core/target/release/mailmind-server /mailmind-server

# What runs: the server and the page, as a user of its own, over the data in /data. It listens on 127.0.0.1 only, so a
# person reaches it on the machine it runs on (the compose file gives it the host's network): over an SSH tunnel for
# now, and behind the install's HTTPS name once it has one (#97). The roots of trust are for TLS to mail servers.
# tzdata-legacy holds the zones' older names (Asia/Calcutta, Europe/Kiev), which Chrome and other V8 browsers still
# send as a person's time zone, and which trixie's tzdata leaves out.
FROM debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates tzdata-legacy \
 && rm -rf /var/lib/apt/lists/* \
 && groupadd --system --gid 10001 mailmind \
 && useradd --system --uid 10001 --gid 10001 --home-dir /data --no-create-home --shell /usr/sbin/nologin mailmind \
 && mkdir -m 700 /data \
 && chown 10001:10001 /data
COPY --from=server /mailmind-server /usr/local/bin/mailmind-server
COPY --from=page /src/web/dist /usr/share/mailmind/page
ENV MAILMIND_HOME=/data MAILMIND_WEB_DIR=/usr/share/mailmind/page
LABEL org.opencontainers.image.title="MailMind webmail" \
      org.opencontainers.image.source="https://github.com/lanterno/mailmind" \
      org.opencontainers.image.licenses="MIT"
USER 10001:10001
VOLUME /data
ENTRYPOINT ["/usr/local/bin/mailmind-server"]
CMD ["8721"]
