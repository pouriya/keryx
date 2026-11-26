//! The local `SentencePiece` tokenizer, shared with XN-PTTS.

use anyhow::{Context, Result, bail};
use std::sync::Arc;

pub struct Tokenizer(sentencepiece::SentencePieceProcessor);

impl Tokenizer {
    /// Loads the tokenizer from its protobuf bytes.
    pub fn from_bytes(n_bins: usize, bytes: &[u8]) -> Result<Self> {
        let processor = sentencepiece::SentencePieceProcessor::from_serialized_proto(bytes)
            .context("cannot load the Cilla SentencePiece tokenizer")?;
        if processor.len() != n_bins {
            bail!(
                "Cilla tokenizer has vocabulary size {}, but the model needs {n_bins}",
                processor.len()
            );
        }
        Ok(Self(processor))
    }

    pub fn encode(&self, text: &str) -> Result<Vec<u32>> {
        Ok(self
            .0
            .encode(text)?
            .into_iter()
            .map(|piece| piece.id)
            .collect())
    }

    pub fn count(&self, text: &str) -> Result<usize> {
        Ok(self.0.encode(text)?.len())
    }
}

/// The tokenizer as XN-PTTS's flow LM holds it.
pub struct SharedTokenizer(pub Arc<Tokenizer>);

impl ptts::Tokenizer for SharedTokenizer {
    fn encode(&self, text: &str) -> xn::Result<Vec<u32>> {
        self.0
            .encode(text)
            .map_err(|error| xn::Error::msg(format!("{error:#}")))
    }

    fn decode(&self, tokens: &[u32]) -> xn::Result<String> {
        self.0
            .0
            .decode_piece_ids(tokens)
            .map_err(|error| xn::Error::msg(format!("{error:#}")))
    }
}
