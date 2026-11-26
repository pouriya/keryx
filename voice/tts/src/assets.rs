//! Assets loaded from the local Cilla model directory.

use crate::{audio, config::Config, tokenizer::Tokenizer};
use anyhow::{Context, Result, bail};
use clap::ValueEnum;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const WEIGHTS: &str = "model.safetensors";
const CONFIG: &str = "config.yaml";
const TOKENIZER: &str = "tokenizer.model";
const WOMAN_PROMPT: &str = "prompts/voice1.wav";
const MAN_PROMPT: &str = "prompts/voice2.wav";

pub const MODEL_FILES: &[&str] = &[WEIGHTS, CONFIG, TOKENIZER, WOMAN_PROMPT, MAN_PROMPT];

/// The two prompts distributed with Cilla Lite.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ValueEnum)]
pub enum Voice {
    /// The woman's voice.
    #[default]
    Woman,
    /// The man's voice.
    Man,
}

pub struct Assets {
    pub weights: PathBuf,
    pub config: Config,
    pub tokenizer: Arc<Tokenizer>,
    pub woman: (Vec<f32>, u32),
    pub man: (Vec<f32>, u32),
}

impl Assets {
    pub fn load(directory: &Path) -> Result<Self> {
        let config = std::fs::read_to_string(directory.join(CONFIG))
            .context("cannot read the Cilla configuration")?;
        let config = Config::for_cilla(&config)?;
        let tokenizer =
            std::fs::read(directory.join(TOKENIZER)).context("cannot read the Cilla tokenizer")?;
        Ok(Self {
            weights: directory.join(WEIGHTS),
            tokenizer: Arc::new(Tokenizer::from_bytes(
                config.flow_lm.lookup_table.n_bins,
                &tokenizer,
            )?),
            config,
            woman: decode_prompt(&directory.join(WOMAN_PROMPT))?,
            man: decode_prompt(&directory.join(MAN_PROMPT))?,
        })
    }
}

fn decode_prompt(path: &Path) -> Result<(Vec<f32>, u32)> {
    let bytes = std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    let (pcm, sample_rate) =
        audio::decode_wav(&bytes).with_context(|| format!("cannot decode {}", path.display()))?;
    if sample_rate != crate::SAMPLE_RATE {
        bail!(
            "{} has sample rate {sample_rate}, expected {}",
            path.display(),
            crate::SAMPLE_RATE
        );
    }
    let seconds = pcm.len() / sample_rate as usize;
    if !(3..=10).contains(&seconds) {
        bail!("{} is not a 3–10 second voice prompt", path.display());
    }
    Ok((pcm, sample_rate))
}
