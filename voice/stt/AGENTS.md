# keryx-stt

The standalone STT tool follows the [voice workspace decisions](../AGENTS.md). Its first source,
`taraneh`, comes from `/p/test/stt` and loads a local Whisper GGML file at runtime. Preserve the
import's Taraneh decoder tuning within that source, with room to add another source independently.
The current source exposes Persian and English with explicit language selection.

- `file` handles complete voice recordings. Decode Keryx Ogg/Opus to 16 kHz mono directly.
  Imported input handling in `src/audio.rs` already reads WAV and raw PCM and performs resampling.
- `stream` reads mono S16LE PCM at the caller's explicit rate. Use the imported `AudioStream`
  and recognition callback as the starting point. Keep resampler state across reads, emit one
  UTF-8 JSON line per finalized segment with timestamps, and flush on EOF. The source's current
  segment timestamps describe VAD bounds in microseconds. Keep the VAD padding during idle
  periods so a long silence uses bounded memory.
- `capabilities` describes the CLI and sources without loading weights. Provide the configurable
  thread count with a default of one.
- `measure` transcribes the embedded `src/measure.wav` using the configured model, language and
  threads. The fixture is the first second of `/p/test/stt/tests/fixtures/farsi-woman.wav`,
  converted to mono 16-bit PCM at 16 kHz. A usable transcript and at least one segment are required.

The initial F16 GGML model was converted from [Taraneh-WBase at
`8fdba9ee5b7cd82537f7c86dc86cdf3cdfaaeef2`](https://huggingface.co/areffarhadi/Taraneh-WBase/tree/8fdba9ee5b7cd82537f7c86dc86cdf3cdfaaeef2).
Its upstream Whisper MIT notice is in `LICENSE`. The import's local `whisper-rs` fork carries the
logits filter used by Taraneh. The workspace selects it through Cargo's patch table.

Import references include `/p/test/stt/docs/KERYX.md`, `src/stream.rs`, `src/model.rs` and
`models/taraneh-wbase/README.md` under that source checkout.
