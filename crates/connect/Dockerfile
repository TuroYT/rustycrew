# From the root of the repository:
#   docker build -f crates/connect/Dockerfile -t rustycrew-connect .
# The digests name one image each: a tag can be moved to another. Renovate updates them.
FROM rust:1-bookworm@sha256:2c873f08f668851095c2df73442a1a3097ba696d5a3ad46b05b52b69cf6b2e19 AS build
WORKDIR /src
# Before the sources, so that a change there does not install them again.
COPY rust-toolchain.toml .
RUN rustup toolchain install && cargo install --locked trunk@0.22.3
COPY . .
# The program embeds the web client, so that one is built first.
RUN (cd crates/web && trunk build --release --locked) \
 && cargo build --release --locked -p rustycrew-connect \
 && mkdir /empty

FROM gcr.io/distroless/cc-debian12:nonroot@sha256:9dac0a79194e45a7da0158a9c6da57b217585af0786db3845d1f0ec1a0dd182f
COPY --from=build /src/target/release/rustycrew-connect /rustycrew-connect
COPY --from=build --chown=nonroot:nonroot /empty /data
VOLUME /data
EXPOSE 8080
HEALTHCHECK CMD ["/rustycrew-connect", "healthcheck"]
ENTRYPOINT ["/rustycrew-connect"]
