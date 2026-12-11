# syntax=docker/dockerfile:1

FROM rust:1.100-alpine AS build
WORKDIR /src
RUN apk add --no-cache musl-dev

COPY Cargo.toml Cargo.lock ./
RUN --mount=type=cache,target=/usr/local/cargo/registry cargo fetch --locked

COPY src ./src
COPY migrations ./migrations
COPY web ./web
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked && \
    cp target/release/server target/release/database target/release/pdf-generator /usr/local/bin/

FROM alpine:3.23
RUN apk add --no-cache ca-certificates && \
    addgroup -S app && adduser -S -G app app

WORKDIR /app
COPY --from=build /usr/local/bin/server /usr/local/bin/server
COPY --from=build /usr/local/bin/database /usr/local/bin/database
COPY --from=build /usr/local/bin/pdf-generator /usr/local/bin/pdf-generator
COPY --from=build --chown=app:app /src/web ./web
RUN mkdir -p /app/var/uploads/tasks && chown -R app:app /app/var

USER app
EXPOSE 8080
CMD ["server"]
