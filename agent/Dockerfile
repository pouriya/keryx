ARG DOCKER_REGISTRY
ARG DOCKER_ALPINE_VERSION=3.23
ARG VOICE_IMAGE

FROM ${DOCKER_REGISTRY}rust:alpine${DOCKER_ALPINE_VERSION} AS builder
RUN apk add --no-cache build-base
WORKDIR /keryx
COPY Cargo.toml Cargo.lock ./
COPY server/Cargo.toml server/
COPY core/Cargo.toml core/
COPY moq/Cargo.toml moq/
COPY web/wasm/Cargo.toml web/wasm/
COPY android/ffi/Cargo.toml android/ffi/
COPY agent/Cargo.toml agent/
RUN for member in server core moq web/wasm android/ffi agent; do \
        mkdir -p "$member/src" && touch "$member/src/lib.rs"; \
    done \
    && echo 'fn main() {}' > agent/src/main.rs \
    && cargo build -p keryx-agent --release --locked \
    && rm -r agent/src core/src
COPY core/src core/src
COPY core/fonts/graph core/fonts/graph
COPY agent/src agent/src
RUN touch core/src/lib.rs agent/src/main.rs agent/src/lib.rs \
    && cargo build -p keryx-agent --release --locked

FROM ${DOCKER_REGISTRY}alpine:${DOCKER_ALPINE_VERSION} AS alpine

FROM ${VOICE_IMAGE:-alpine}
ARG VOICE_IMAGE
RUN case "$VOICE_IMAGE" in ''|*@sha256:*) ;; *) echo "VOICE_IMAGE must be pinned by digest" >&2; exit 1 ;; esac \
    && apk add --no-cache bash git curl \
    && mkdir -p /var/lib/keryx-agent
COPY --from=builder /keryx/target/release/keryx-agent /usr/local/bin/keryx-agent
VOLUME /var/lib/keryx-agent
ENTRYPOINT ["keryx-agent", "--config", "/var/lib/keryx-agent/agent.toml"]
CMD ["run"]
