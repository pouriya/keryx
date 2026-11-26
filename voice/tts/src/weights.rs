//! Loading Pocket TTS safetensors weights into XN-PTTS, whose tensor names differ.

use anyhow::{Context, Result};
use std::path::Path;

const SPEAKER_SINK: &str = "flow_lm.condition_provider.conditioners.speaker_wavs.sink";

/// Maps Pocket TTS key names to XN-PTTS ones.
fn remap_key(name: &str) -> Option<String> {
    let name = ptts::loader::remap_key(name)?;
    // Pocket TTS prepends `bos_before_voice` to the voice prompt, which XN-PTTS models as the
    // sink of the `speaker_wavs` conditioning; see `Config::to_ptts`.
    if name == "flow_lm.bos_before_voice" {
        return Some(SPEAKER_SINK.to_string());
    }
    Some(name)
}

/// The weights as XN-PTTS loads them, on the caller-selected device.
pub struct Weights<B: xn::Backend> {
    pub vb: xn::nn::Path<B>,
}

/// Loads a local safetensors checkpoint, moving its buffer into the variable builder.
pub fn load<B: xn::Backend>(path: &Path, device: B) -> Result<Weights<B>> {
    let bytes = std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    let vb = xn::nn::VB::from_bytes_with_key_map(vec![bytes], device, remap_key)
        .context("cannot load the Cilla Lite weights")?;
    Ok(Weights { vb: vb.root() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_bos_becomes_the_conditioner_sink() {
        assert_eq!(
            remap_key("flow_lm.bos_before_voice").as_deref(),
            Some(SPEAKER_SINK)
        );
    }
}
