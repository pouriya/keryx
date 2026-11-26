# Shared voice audio

Follow the [voice workspace decisions](../AGENTS.md). The standalone tools share Ogg/Opus handling
using libopus in-process. Decode voice-note input to the STT model's 16 kHz mono PCM. Encode TTS
voice notes from 24 kHz mono PCM. The Ogg Opus timeline uses the fixed 48 kHz granule clock.
Account for codec pre-skip and end trimming when converting between the granule timeline and
the samples exposed to the CLIs.

Generated notes carry playable Ogg/Opus plus preview metadata for the agent. Duration and the
64-amplitude waveform travel through the existing encrypted Keryx voice attachment description.
The raw PCM streams used by the CLIs bypass the Ogg container.

The [codec measurements](../AGENTS.md#measurements) informed this choice. The author chose the Rust
`ogg` and `opus` crates for container handling and libopus bindings. The Makefile and Alpine
builder link libopus into the tools. Voice notes use a 24 kbps Opus bitrate, matching Android's
recorder, and the preview takes the peak amplitude within each of 64 slices of the native PCM.
