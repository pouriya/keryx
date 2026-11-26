# keryx-tts

The standalone TTS tool follows the [voice workspace decisions](../AGENTS.md). Its first source,
`cilla`, comes from `/p/test/tts` and loads a local directory containing the model weights,
tokenizer, configuration and the two voice prompts. Preserve the Persian normalization and model
tuning in the Cilla source. Cilla currently synthesizes Persian using the `woman` and `man`
prompts. Keep the imported license and provenance with the current non-commercial distribution.

- `file` handles complete text input and can generate an Ogg/Opus voice note directly from
  native 24 kHz mono synthesis. Produce the voice preview from the generated audio. It carries
  the duration in milliseconds and 64 one-byte amplitudes.
- `stream` reads complete UTF-8 text chunks separated by newlines and emits native 24 kHz
  mono S16LE PCM on stdout. Reuse the loaded engine across input lines. Cilla's imported stream
  callback makes audio available in completed chunks after its synthesis recovery and trimming.
- `capabilities` describes the CLI and sources without loading weights. Provide the configurable
  worker count with a default of one.
- `measure` synthesizes the embedded phrase `سلام` using the configured model, voice and threads.
  It encodes the audio and computes the preview in memory.

Import references include `/p/test/tts/README.md`, `docs/KERYX.md`, `src/lib.rs` and
`THIRD_PARTY_NOTICES.md` under that source checkout.
