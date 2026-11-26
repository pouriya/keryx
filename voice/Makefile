DOCKER_REGISTRY ?=
DOCKER_ALPINE_VERSION ?= 3.23
VOICE_TAG ?= keryx-voice:0.1.0

# Use whisper.cpp's shipped bindings and link libopus into both tools.
export WHISPER_DONT_GENERATE_BINDINGS := 1
export OPUS_STATIC := 1
# The libopus source in audiopus_sys declares CMake 3.1 compatibility.
export CMAKE_POLICY_VERSION_MINIMUM ?= 3.5
export TARANEH_MODEL_DIR CILLA_MODEL_DIR VOICE_TAG

release:
	cargo build --workspace --release --locked

test:
	cargo test --workspace --locked

lint:
	cargo fmt --all --check
	cargo clippy --workspace --all-targets --locked --no-deps -- -D warnings

docker:
	@test -f "$${TARANEH_MODEL_DIR}/ggml-model-f16.bin" || { echo "give TARANEH_MODEL_DIR containing ggml-model-f16.bin" >&2; exit 1; }
	@test -f "$${CILLA_MODEL_DIR}/model.safetensors" || { echo "give CILLA_MODEL_DIR containing the Cilla assets" >&2; exit 1; }
	docker build \
		--build-arg DOCKER_REGISTRY="$(DOCKER_REGISTRY)" \
		--build-arg DOCKER_ALPINE_VERSION="$(DOCKER_ALPINE_VERSION)" \
		--build-context taraneh="$${TARANEH_MODEL_DIR}" \
		--build-context cilla="$${CILLA_MODEL_DIR}" \
		--tag "$${VOICE_TAG}" .

.PHONY: release test lint docker
