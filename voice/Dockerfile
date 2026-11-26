ARG DOCKER_REGISTRY
ARG DOCKER_ALPINE_VERSION=3.23

FROM ${DOCKER_REGISTRY}rust:alpine${DOCKER_ALPINE_VERSION} AS builder
RUN apk add --no-cache build-base cmake git pkgconf
WORKDIR /voice
ENV GGML_NATIVE=OFF
ENV CMAKE_POLICY_VERSION_MINIMUM=3.5
ENV OPUS_STATIC=1
ENV WHISPER_DONT_GENERATE_BINDINGS=1
ENV RUSTFLAGS="-C target-feature=-crt-static"

COPY Cargo.toml Cargo.lock ./
COPY audio/Cargo.toml audio/
COPY stt/Cargo.toml stt/
COPY tts/Cargo.toml tts/
COPY stt/vendor/whisper-rs stt/vendor/whisper-rs
COPY audio/src audio/src
COPY stt/src stt/src
COPY tts/src tts/src
RUN cargo build --workspace --release --locked

FROM ${DOCKER_REGISTRY}alpine:${DOCKER_ALPINE_VERSION}
RUN apk add --no-cache libstdc++
COPY --from=builder /voice/target/release/keryx-stt /voice/target/release/keryx-tts /usr/local/bin/

COPY --from=taraneh /ggml-model-f16.bin /usr/local/share/keryx/voice/taraneh/
COPY --from=taraneh /README.md /LICENSE /usr/local/share/keryx/voice/taraneh/
COPY --from=cilla /config.yaml /model.safetensors /tokenizer.model /README.md /SHA256SUMS /usr/local/share/keryx/voice/cilla/
COPY --from=cilla /prompts/voice1.wav /prompts/voice2.wav /usr/local/share/keryx/voice/cilla/prompts/
COPY tts/LICENSE tts/THIRD_PARTY_MIT_LICENSE.txt tts/THIRD_PARTY_NOTICES.md /usr/local/share/keryx/voice/cilla/
