# From the root of the repository:
#   docker build -f crates/connect/Dockerfile -t rustycrew-connect .
FROM rust:1-bookworm AS build
WORKDIR /src
# Before the sources, so that a change there does not install them again.
COPY rust-toolchain.toml .
RUN rustup toolchain install && cargo install --locked trunk@0.22.3
COPY . .
# The program embeds the web client, so that one is built first.
RUN (cd crates/web && trunk build --release --locked) \
 && cargo build --release --locked -p rustycrew-connect \
 && mkdir /empty

FROM gcr.io/distroless/cc-debian12:nonroot
COPY --from=build /src/target/release/rustycrew-connect /rustycrew-connect
COPY --from=build --chown=nonroot:nonroot /empty /data
VOLUME /data
EXPOSE 8080
HEALTHCHECK CMD ["/rustycrew-connect", "healthcheck"]
ENTRYPOINT ["/rustycrew-connect"]
