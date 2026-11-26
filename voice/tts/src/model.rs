//! Cilla Lite inference, adapted from Kyutai's pinned Rust Pocket TTS adapter.
//!
//! One generation is buffered so the Farsi layer can retry runaway output before publishing it.
//! Within that buffer, latents still stream to the Mimi decoder on its own thread.
//!
//! Sample counts and bounded timing calculations intentionally use floating-point arithmetic.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

use crate::config::{Config, FlowType};
use crate::rng::NoiseRng;
use crate::tokenizer::{SharedTokenizer, Tokenizer};
use anyhow::{Context, Result, bail};
use ptts::flow_lm::{FlowLMState, StepInput};
use ptts::transformer::{LayerAttentionState, StreamingTransformerState};
use ptts::tts_model::{MimiEnc, TTSModel, TTSState};
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::TryRecvError;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use xn::{Backend, BackendQ, Tensor, WithDTypeF};

const TOKENS_PER_SECOND_ESTIMATE: f64 = 3.0;
const GEN_SECONDS_PADDING: f64 = 2.0;

/// A voice-conditioned transformer prefix. It is copied into fresh buffers for each generation.
pub struct VoiceState<Q: BackendQ> {
    transformer_state: StreamingTransformerState<Q::T, Q::B>,
}

impl<Q: BackendQ> VoiceState<Q> {
    pub fn len(&self) -> usize {
        match self.transformer_state.layer_states.first() {
            Some(LayerAttentionState::FlowLm(state)) => state.current_end,
            _ => 0,
        }
    }
}

/// Audio and termination information for exactly one text chunk.
pub struct Generation {
    pub audio: Vec<f32>,
    pub hit_length_cap: bool,
}

pub struct TtsModel<Q: BackendQ> {
    pub config: Config,
    model: TTSModel<Q>,
    encoder: MimiEnc<Q>,
    rng: Mutex<NoiseRng>,
}

impl<Q: BackendQ> TtsModel<Q> {
    pub fn load(
        weights: &Path,
        config: Config,
        tokenizer: Arc<Tokenizer>,
        device: Q::B,
        temperature: f32,
        seed: u64,
    ) -> Result<Self> {
        let decode_steps = match config.flow_type() {
            FlowType::Drifting | FlowType::Pointwise | FlowType::Lsd | FlowType::FlowMatching => 1,
        };
        let ptts_config = config.to_ptts(decode_steps, config.default_eos_threshold)?;
        let weights = crate::weights::load(weights, device)?;
        let model = TTSModel::<Q>::load(
            &weights.vb,
            Box::new(SharedTokenizer(tokenizer)),
            &ptts_config,
            &HashMap::new(),
        )?;
        let encoder = MimiEnc::<Q>::load(&weights.vb, &ptts_config)
            .context("the Cilla model has no usable voice encoder")?;
        drop(weights);
        Ok(Self {
            config,
            model,
            encoder,
            rng: Mutex::new(NoiseRng::new(temperature, None, seed)?),
        })
    }

    pub fn sample_rate(&self) -> usize {
        self.config.mimi.sample_rate
    }

    pub fn device_name(&self) -> String {
        self.model.device().name()
    }

    /// Encodes a mono voice prompt, resampling it only when necessary.
    pub fn voice_from_pcm(&self, pcm: &[f32], sample_rate: u32) -> Result<VoiceState<Q>> {
        if pcm.is_empty() {
            bail!("the Cilla voice prompt is empty");
        }
        let audio = if sample_rate as usize == self.sample_rate() {
            pcm.to_vec()
        } else {
            ptts::audio::resample(pcm.to_vec(), sample_rate as usize, self.sample_rate())?
        };
        let audio = end_on_pause(&audio, self.sample_rate());
        let data = audio.iter().map(|&value| Q::T::from_f32(value)).collect();
        let audio = Tensor::from_vec(data, (1, 1, audio.len()), self.model.device())?;
        let conditioning = self.encoder.encode_audio(&audio)?;
        let frames = conditioning.dim(1usize)?;
        let mut state = self
            .model
            .init_flow_lm_state(1, self.model.voice_prompt_len(frames))?;
        self.model.prompt_audio(&mut state, &conditioning)?;
        Ok(VoiceState {
            transformer_state: state.flow_lm_state.transformer_state,
        })
    }

    fn max_generation_frames(&self, token_count: usize) -> usize {
        let seconds = token_count as f64 / TOKENS_PER_SECOND_ESTIMATE + GEN_SECONDS_PADDING;
        (seconds * self.config.mimi.frame_rate).ceil() as usize
    }

    /// Generates one already-normalized chunk without applying upstream's generic text splitter.
    pub fn generate_chunk(
        &self,
        voice: &VoiceState<Q>,
        text: &str,
        stop: &AtomicBool,
    ) -> Result<Generation> {
        let started = Instant::now();
        let tokens = self.model.flow_lm.conditioner.tokenize(text)?;
        if tokens.is_empty() {
            bail!("nothing to synthesize: the normalized chunk has no tokens");
        }
        let max_gen_len = self.max_generation_frames(tokens.len());
        let seq_budget = voice.len() + tokens.len() + max_gen_len;
        let transformer_state = voice.transformer_state.with_seq_budget(seq_budget)?;
        let mut state = TTSState {
            flow_lm_state: FlowLMState {
                transformer_state,
                conditions: None,
            },
        };
        self.model.prompt_text(&mut state, &tokens)?;

        let (latent_tx, latent_rx) = std::sync::mpsc::channel();
        let mut audio = Vec::new();
        let (generated, decoder_result) = std::thread::scope(|scope| {
            let worker = scope.spawn(|| self.decode_worker(latent_rx, &mut audio, stop));
            let generated =
                self.autoregressive_generation(&mut state, max_gen_len, &latent_tx, stop);
            let _ = latent_tx.send(None);
            let result = worker
                .join()
                .unwrap_or_else(|_| Err(anyhow::anyhow!("the Mimi decoder panicked")));
            (generated, result)
        });
        // A decoder failure is the root cause when it closes the latent channel and generation
        // subsequently fails to send. Never replace it with the secondary send error.
        decoder_result?;
        let hit_length_cap = generated?;
        if stop.load(Ordering::Relaxed) {
            bail!("synthesis cancelled");
        }
        log::debug!(
            "generated {} samples for {text:?} in {} ms",
            audio.len(),
            started.elapsed().as_millis()
        );
        Ok(Generation {
            audio,
            hit_length_cap,
        })
    }

    /// Returns whether the length cap, rather than EOS or cancellation, ended generation.
    fn autoregressive_generation(
        &self,
        state: &mut TTSState<Q>,
        max_gen_len: usize,
        latent_tx: &std::sync::mpsc::Sender<Option<Tensor<Q::T, Q::B>>>,
        stop: &AtomicBool,
    ) -> Result<bool> {
        let mut previous = None;
        let mut eos_step = None;
        for generation_step in 0..max_gen_len {
            if stop.load(Ordering::Relaxed) {
                return Ok(false);
            }
            let input = match &previous {
                None => StepInput::Bos { batch: 1 },
                Some(latent) => StepInput::Latent(latent),
            };
            let (latent, is_eos) = {
                let mut rng = self
                    .rng
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                self.model.generate_step(state, input, &mut *rng)?
            };
            if is_eos && eos_step.is_none() {
                eos_step = Some(generation_step);
            }
            // Cilla uses frames_after_eos=0: the EOS-producing latent is not decoded.
            if eos_step.is_some() {
                return Ok(false);
            }
            if latent_tx.send(Some(latent.clone())).is_err() {
                return Ok(false);
            }
            previous = Some(latent);
        }
        Ok(true)
    }

    #[allow(clippy::needless_pass_by_value)] // The MPSC receiver moves to the decoder thread.
    fn decode_worker(
        &self,
        latent_rx: std::sync::mpsc::Receiver<Option<Tensor<Q::T, Q::B>>>,
        output: &mut Vec<f32>,
        stop: &AtomicBool,
    ) -> Result<()> {
        let mut mimi_state = self.model.init_mimi_state(1)?;
        let fade_len = self.sample_rate() / 200;
        let mut fade_in = true;
        while let Ok(Some(latent)) = latent_rx.recv() {
            if stop.load(Ordering::Relaxed) {
                return Ok(());
            }
            let mut latents = vec![latent];
            let mut finished = false;
            loop {
                match latent_rx.try_recv() {
                    Ok(Some(latent)) => latents.push(latent),
                    Ok(None) | Err(TryRecvError::Disconnected) => {
                        finished = true;
                        break;
                    }
                    Err(TryRecvError::Empty) => break,
                }
            }
            let refs: Vec<_> = latents.iter().collect();
            let batch = Tensor::cat(&refs, 1)?;
            let audio = self.model.decode_latent(&batch, &mut mimi_state)?;
            let mut pcm = audio.to_vec()?;
            if fade_in {
                let count = fade_len.min(pcm.len());
                for (index, sample) in pcm[..count].iter_mut().enumerate() {
                    *sample *= if fade_len > 1 {
                        index as f32 / (fade_len - 1) as f32
                    } else {
                        0.0
                    };
                }
                fade_in = false;
            }
            output.extend_from_slice(&pcm);
            if finished {
                break;
            }
        }
        Ok(())
    }
}

/// Trims a voice prompt's trailing loudness and adds a short pause, as in Pocket TTS.
fn end_on_pause(wav: &[f32], sample_rate: usize) -> Vec<f32> {
    const FRAME_SEC: f64 = 0.02;
    const FLOOR_DB: f32 = 40.0;
    const FADE_SEC: f64 = 0.05;
    const PAUSE_SEC: f64 = 0.1;
    let frame = (FRAME_SEC * sample_rate as f64) as usize;
    if frame == 0 || wav.len() < frame {
        return wav.to_vec();
    }
    let db: Vec<f32> = wav
        .chunks(frame)
        .map(|chunk| {
            let square = chunk.iter().map(|value| value * value).sum::<f32>() / chunk.len() as f32;
            10.0 * square.max(1e-10).log10()
        })
        .collect();
    let max_db = db.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let last_loud = db
        .iter()
        .rposition(|&value| value > max_db - FLOOR_DB)
        .unwrap_or(0);
    let end = ((last_loud + 1) * frame).min(wav.len());
    let mut out = wav[..end].to_vec();
    let fade = ((FADE_SEC * sample_rate as f64) as usize).min(end);
    for index in 0..fade {
        let gain = if fade == 1 {
            1.0
        } else {
            1.0 - index as f32 / (fade - 1) as f32
        };
        out[end - fade + index] *= gain;
    }
    out.extend(std::iter::repeat_n(
        0.0,
        (PAUSE_SEC * sample_rate as f64) as usize,
    ));
    out
}
