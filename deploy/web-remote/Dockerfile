FROM rust:1.98.1-bookworm AS build
WORKDIR /build
COPY Cargo.lock .
COPY services/web-relay/Cargo.toml services/web-relay/
COPY services/web-relay/src services/web-relay/src
COPY crates/remote-web-crypto/Cargo.toml crates/remote-web-crypto/
COPY crates/remote-web-crypto/src crates/remote-web-crypto/src
COPY services/web-account/Cargo.toml services/web-account/build.rs services/web-account/
COPY services/web-account/src services/web-account/src
COPY services/web-account/migrations services/web-account/migrations
COPY crates/web-identity/Cargo.toml crates/web-identity/
COPY crates/web-identity/src crates/web-identity/src
# Trim unrelated workspace members. Refuse any registry package that isn't
# pinned by the root lock, before building code from the trimmed lock.
RUN printf '[workspace]\nresolver="2"\nmembers=["services/web-account","crates/web-identity","services/web-relay","crates/remote-web-crypto"]\n' > Cargo.toml && \
    cp Cargo.lock root.lock && cargo fetch && \
    awk '/^checksum = / {print}' Cargo.lock > hashes && \
    while read -r hash; do grep -Fqx "$hash" root.lock || exit 1; done < hashes && \
    cargo build --frozen --release -p web-relay -p web-account

FROM debian:bookworm-slim AS base
COPY --from=build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --chmod=0755 deploy/web-remote/scripts/healthcheck.sh /usr/local/bin/
USER 65532:65532

FROM base AS account
COPY --from=build /build/target/release/web-account /usr/local/bin/
ENTRYPOINT ["/usr/local/bin/web-account"]

FROM base AS relay
COPY --from=build /build/target/release/web-relay /usr/local/bin/
ENTRYPOINT ["/usr/local/bin/web-relay"]
