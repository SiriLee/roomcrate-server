# Keep the Rust image tag in sync with rust-toolchain.toml.
FROM rust:1.98.1-alpine3.23 AS build

WORKDIR /src

COPY Cargo.toml Cargo.lock ./
COPY src ./src

RUN cargo build --release --locked --bin roomcrate

FROM alpine:3.23 AS runtime

RUN addgroup -S -g 10001 roomcrate \
    && adduser -S -u 10001 -G roomcrate -H -s /sbin/nologin roomcrate \
    && mkdir -p /var/lib/roomcrate /run/roomcrate \
    && chown roomcrate:roomcrate /var/lib/roomcrate /run/roomcrate \
    && chmod 0700 /var/lib/roomcrate /run/roomcrate

COPY --from=build /src/target/release/roomcrate /usr/local/bin/roomcrate

ENV ROOMCRATE_CONFIG=/etc/roomcrate/config.toml

EXPOSE 8080
STOPSIGNAL SIGTERM
USER roomcrate:roomcrate

ENTRYPOINT ["/usr/local/bin/roomcrate"]
CMD ["serve"]
