# Keryx speech tools

The author approved this design on 2026-11-26. This directory holds `keryx-stt` and `keryx-tts`
in their own Cargo workspace and lockfile. The source imports are at `/p/test/stt` and
`/p/test/tts`. Agent integration is specified in
[agent/AGENTS.md](../agent/AGENTS.md#speech-for-voice-notes).

## Layout and distribution

- `stt/` holds the CLI and the first recognition source. `tts/` holds the CLI and the first
  synthesis source. `audio/` holds their shared in-process Ogg/Opus handling. Each directory has
  its own implementation notes. The standalone workspace has its own build through
  `voice/Makefile`.
- Host builds use local model files at runtime. The author chose Alpine for the prebuilt voice
  image. `voice/Dockerfile` builds both executables and copies both model directories as local files.
  A local agent build can inherit a digest-pinned `VOICE_IMAGE` so rebuilds can reuse the speech layer.
- Include Cilla in the current non-commercial distribution, as the author chose. The local
  source checkout records CC BY-NC 4.0 for Cilla and its assets, and carries its license,
  attribution and third-party notices. Taraneh-WBase is MIT. Preserve both projects' provenance
  and applicable notices with the imports and image.

## CLI contract

- Both CLIs have `file`, `stream`, `capabilities` and `measure` subcommands. `file` takes a complete
  audio file or text input. `stream` reads stdin and writes results to stdout. `capabilities`
  prints machine-readable JSON about the CLI contract and the supported sources without loading
  the models. The agent invokes the CLIs through the absolute paths in its config.
- **`measure`, chosen by the author,** takes the same model, thread count and language or voice
  as `file`. It runs one embedded input through model loading and inference and writes
  `{"elapsed_ms":N}` as JSON. STT uses a one-second WAV. TTS uses a short phrase and also times
  Ogg Opus encoding and preview generation. The agent gives each measurement its own 20-second
  deadline. The capabilities contract stays at version 1.
- The author chose `file --input PATH` for STT and `file --output PATH` for TTS. File transcription
  reads Ogg Opus or WAV and writes one JSON object with `text` and `segments`. Each segment includes
  `start_us`, `end_us` and `text`. File synthesis reads complete UTF-8 text from stdin and writes a
  new Ogg Opus file and a JSON reply with `duration_ms` and `waveform`. STT streaming takes
  `--sample-rate HZ`. Both operation subcommands take `--source`, `--model`, `--threads` and the
  tool's `--language` or `--voice`. Standalone defaults follow the imported tools for Persian
  (`fa`) and the `woman` prompt.
- `capabilities` replies with `version: 1` and a `sources` map keyed by source ID. Each source lists
  `model_files` relative to the configured model directory, or `["."]` for a single model file.
  STT lists `languages`, and TTS lists `voices`. The author chose this structure so the agent can
  verify future model layouts without knowing each source in advance.
- The initial source IDs are `taraneh` for STT and `cilla` for TTS. These identify the imported
  model-specific processing as well as the loader. Taraneh uses Whisper GGML with its own token
  suppression. Cilla uses Pocket TTS with its Persian text normalizer and tuned generation.
  Additional sources can be added behind the same CLI contract. The local model path is a GGML
  file for Taraneh and an asset directory for Cilla.
- Each CLI accepts `--threads` and defaults to one. The agent uses the operator's setting.
  A hard 100 millicore limit applies to the whole agent container, including its speech
  subprocesses. A larger host can raise the worker count explicitly.
- Voice notes use Ogg/Opus, handled inside the CLIs using libopus and shared Ogg handling.
  Decode incoming notes directly to 16 kHz mono for recognition. Encode synthesized notes from
  24 kHz mono directly. Ogg Opus granule positions still use the standard 48 kHz clock.
- Streaming audio is mono PCM signed 16-bit little-endian. STT takes an explicit input sample
  rate, so callers can send audio at the rate they already have. STT emits one JSON line per
  finalized segment and flushes any pending segment at EOF. TTS takes one complete UTF-8 text
  chunk per line and flushes audio from its native 24 kHz output as synthesis completes each
  chunk. Both streams can produce results while stdin is still open.

## Build and usage

Run `make -C voice release` with Rust 1.88 or newer, a C/C++ toolchain and CMake. It builds
`voice/target/release/keryx-stt` and `voice/target/release/keryx-tts`. The CLIs load only the model paths
supplied on the command line.

```sh
voice/target/release/keryx-stt file --source taraneh --model /path/to/ggml-model-f16.bin --input note.ogg
printf '%s\n' 'سلام.' | voice/target/release/keryx-tts file --source cilla --model /path/to/cilla --output reply.ogg
voice/target/release/keryx-stt measure --source taraneh --model /path/to/ggml-model-f16.bin
voice/target/release/keryx-tts measure --source cilla --model /path/to/cilla
```

Build the voice image with `make -C voice docker TARANEH_MODEL_DIR=... CILLA_MODEL_DIR=...` and
optionally set `VOICE_TAG`. After the image is available by digest, provide its reference as
`VOICE_IMAGE` to `make -C agent docker`. The runtime paths are in the commented voice sections of
[`agent.toml`](../agent/src/agent.toml). Building either image uses the native build toolchain only
in the builder stage.

## Future calls

Keep speech workers warm over multiple turns. A future call controller can decode incoming
MoQ Opus and feed the STT stream, decide when a person finishes a turn from the finalized
segments and pauses, and send completed model sentences to the TTS stream. It can encode and
pace returned PCM as MoQ audio frames while the model writes the rest of the reply. EOF closes
the stream and flushes pending input. Turn boundaries, interruption and cancellation, pacing,
backpressure and latency targets need separate call design and testing.

## Measurements

On the development host, fresh `measure` processes with one worker took 4.31 seconds for
Taraneh in Persian and 5.64 seconds in English. Cilla took 5.53 seconds with `woman` and 4.21
seconds with `man`. All four results classified as `normal`. An agent `check` using both real
tools finished in 9.75 seconds. A separate startup test used sequential 15- and 19-second
measurement subprocesses and passed in 34.04 seconds. The timeout test exited and reaped a hung
measurement subprocess after 20.02 seconds.

On 2026-11-26, the existing release binaries ran in a network-disabled Docker container with
`cpu.max = 10000 100000`, using one STT thread and one Rayon thread for TTS. Each operation
included cold model initialization. Timing is for this host and the listed short inputs.

| Operation | Input or output audio | Wall time |
|-----------|----------------------|-----------|
| Taraneh F16 CPU transcription | 1.96 s Persian WAV input | 112.01 s |
| Cilla F32 CPU synthesis | 1.96 s Persian WAV output | 76.59 s |

The first Alpine voice image was also tested with its own local assets, a disabled network and the
same hard CPU cap. With the one-worker defaults and cold model loading, it transcribed the same
1.96-second WAV in 149.37 seconds and synthesized a 4.00-second note in 133.29 seconds. The synthesis
text differs from the earlier fixture.

A separate codec prototype compared native-rate in-process libopus with conversion through
48 kHz and with FFmpeg launched per job. It used one host CPU, without the Docker quota, and
the median CPU time over nine runs. FFmpeg decoded the generated Ogg files and the decoded sample
counts matched. The longer sample repeats the short fixture. The prototype measurements include
its Python Ogg handling and are not production CLI timings.

| Audio | Decode to 16 kHz directly | Decode at 48 kHz then resample | FFmpeg decode | Encode at 24 kHz directly | Resample then encode at 48 kHz | FFmpeg encode |
|-------|---------------------------|--------------------------------|---------------|---------------------------|--------------------------------|---------------|
| 1.48 s | 2.75 ms | 4.29 ms | 60.69 ms | 31.06 ms | 33.41 ms | 86.86 ms |
| 11.84 s | 22.32 ms | 37.45 ms | 100.30 ms | 244.25 ms | 263.11 ms | 307.56 ms |

Inference and model initialization dominate the measured cost. These results led the author to
choose native-rate codecs and one default worker. The later 20-second startup deadline applies
independently of the script deadline. Local benchmark harnesses are at
`/tmp/keryx-voice-bench.bqM7Ry/{quota.sh,codec.py}`. Codec specifications are in
[RFC 7845](https://www.rfc-editor.org/rfc/rfc7845.html#section-4) and the
[libopus encoder API](https://www.opus-codec.org/docs/opus_api-1.6/group__opus__encoder.html).

## Open: do not decide these, ask

- Registry location, image publication and the deployment's digest-pinned reference.
- Any new limits for speech jobs beyond the agent's existing limits, if needed after measurement.
- Follow-up scope for model optimization at a hard CPU quota, and the future MoQ call controller.
