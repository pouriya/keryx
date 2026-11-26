# Third-party notices

## Cilla Lite model, tokenizer and voice prompts

Source: https://huggingface.co/mehdi-hf/cilla-lite  
Publisher/account: `mehdi-hf`  
License declared by the model repository: **Creative Commons Attribution-NonCommercial 4.0
International (CC BY-NC 4.0)**  
License: https://creativecommons.org/licenses/by-nc/4.0/  
Full license text: `LICENSE`

The voice image carries the unmodified `model.safetensors`, `tokenizer.model`, `prompts/voice1.wav`
and `prompts/voice2.wav`. Their SHA-256 hashes are in the model directory’s `SHA256SUMS`. Cilla Lite is
built on Pocket TTS by Kyutai. Access was obtained through the gated model repository; downstream
users must comply with the model's license and any conditions applicable to their use.

`config.yaml` is read from the supplied local model directory. The tools use the model and tokenizer
files in that directory. The Farsi normalization and synthesis behavior was ported to Rust from
`normalize_fa.py` and `speak_fa.py` in the upstream model repository. The model, tokenizer and audio
bytes were not modified. No claim of endorsement by the model creator, voice contributors or Kyutai
is made.

This distribution is for **non-commercial purposes only**. Generated speech should be identified as
synthetic. Voice use and redistribution require all applicable rights and consent.

## Kyutai Pocket TTS adapter

Source: https://github.com/kyutai-labs/pocket-tts  
Revision: `d28c519caa36766ec917ec006902c20ff1a77e0b`  
License: MIT; see `THIRD_PARTY_MIT_LICENSE.txt`.

`src/config.rs`, `src/model.rs`, `src/rng.rs`, `src/tokenizer.rs` and `src/weights.rs` were adapted
from `rust/src/` at that revision. Changes include embedded-only assets, removal of Hub/server/CLI
functionality, device-generic loading, Cilla-specific generation, and the Farsi pipeline. Kyutai's
MIT copyright/permission notice is retained in the accompanying MIT text. This notice does not
relicense the Cilla Lite assets or remove their non-commercial restriction.

## XN-PTTS / XN / SentencePiece and other Rust dependencies

- XN-PTTS: https://github.com/gabrieldemarmiesse/xn-ptts, revision
  `7efa26973f81bba42cf2ace8da2c1eb9b605d54d`, MIT OR Apache-2.0.
- XN: https://github.com/LaurentMazare/xn, version `0.2.11`, MIT OR Apache-2.0.
- SentencePiece Rust bindings: https://github.com/danieldk/sentencepiece, version `0.14`, MIT OR
  Apache-2.0. They statically link Google SentencePiece (Apache-2.0).
- Exact transitive versions and sources are locked in `Cargo.lock`; their respective license terms
  remain applicable.

Before publishing binaries, generate a complete dependency license bundle (for example with a
reviewed `cargo-about` configuration) and include the required notices. This file identifies the
principal upstream components but is not a substitute for that distribution review.
