# Keryx speech tools

Keryx uses `keryx-stt` to transcribe voice notes and `keryx-tts` to synthesize them.
Enable recognition with `[voice.stt]` and synthesis with `[voice.tts]` in `agent.toml`.
Omit a section to disable that tool. See the [example config](../agent/src/agent.toml) and
[build instructions](AGENTS.md#build-and-usage).

## Minimum tested agent resources

On 2026-11-27, the Alpine agent image and its speech subprocesses ran in one Docker
cgroup on an x86-64 Intel Core i7-1355U host. STT used Taraneh F16 in Persian, and TTS
used Cilla F32 with the `woman` prompt. Each enabled tool used one worker. The Keryx
server ran outside the capped container, and DeepSeek ran remotely through OpenRouter.

CPU sweeps started at 100 millicores and went up in 100m steps. RAM sweeps started at
100 MiB and went up in 100 MiB steps, with swap disabled and CPU set to the first
passing startup limit. Each startup measurement loads its model and has a 20-second
deadline per tool. Live tests used `script_time = "60s"`.

| Enabled tools | Verified Android exchange | First passing startup CPU / RAM | Lowest passing live CPU / RAM | Live peak RAM | Reply time |
| --- | --- | ---: | ---: | ---: | ---: |
| Neither | Text → text | 100m / 100 MiB | 100m / 100 MiB | 12.9 MiB | 2.27 s |
| STT only | Audio → text | 300m / 400 MiB | 300m / 400 MiB | 328.6 MiB | 18.60 s |
| TTS only | Text → voice | 300m / 900 MiB | 300m / 900 MiB | 847.8 MiB | 13.51 s |
| STT + TTS | Audio → voice | 300m / 900 MiB | 300m / 900 MiB | 847.8 MiB | 47.58 s |

The live tests sent a short text message or a two-second Persian Ogg/Opus clip with
Android recorder timestamps from the Android app. The test used a QA build of STT
with the recorder timestamp fix. Each configuration returned the expected encrypted
reply. Timing runs from the server saving the input to saving the reply, including
the remote model call. Peak RAM is the container's cgroup high-water mark.

- All speech configurations timed out at 100m and 200m CPU. The text-only agent passed
  at the first tested limits, 100m and 100 MiB.
- STT was killed at 300 MiB in the STT-only test. TTS was killed at 800 MiB in the
  TTS-only and combined tests, including a combined check at 400m.
- With both tools enabled, 300m completed one live test and timed out during an
  earlier live startup. A live test at 400m and 900 MiB took 35.04 seconds and
  peaked at 858.4 MiB. The two tools run sequentially in this workload.

These limits describe short, single-request tests on this host. Startup times vary
with the host and model, and longer notes or replies can take more time or memory.
