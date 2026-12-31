//! The sentence model (LEAF, Apache-2.0), run on the processor by ONNX Runtime.

use std::path::Path;

use ort::session::Session;
use ort::session::builder::GraphOptimizationLevel;
use ort::value::Tensor;
use sha2::{Digest, Sha256};
use tokenizers::Tokenizer;

use crate::{MODEL_DATA_FILE, MODEL_FILE, MeaningError, TOKENIZER_FILE};

/// How many numbers describe a sentence.
pub const DIM: usize = 768;
/// What the model expects in front of a question. Verses get nothing.
const QUESTION: &str = "Represent this sentence for searching relevant passages: ";
const MAX_TOKENS: usize = 256;

pub struct Model {
    session: Session,
    tokenizer: Tokenizer,
}

fn failed(e: impl std::fmt::Display) -> MeaningError {
    MeaningError::Model(e.to_string())
}

impl Model {
    pub fn load(dir: &Path) -> Result<Self, MeaningError> {
        // Two threads: a sentence takes a few milliseconds, and the rest of the app comes first.
        let session = Session::builder()
            .map_err(failed)?
            .with_optimization_level(GraphOptimizationLevel::Level3)
            .map_err(failed)?
            .with_intra_threads(2)
            .map_err(failed)?
            .commit_from_file(dir.join(MODEL_FILE))
            .map_err(failed)?;
        let mut tokenizer = Tokenizer::from_file(dir.join(TOKENIZER_FILE)).map_err(failed)?;
        tokenizer.with_padding(None);
        tokenizer.with_truncation(None).map_err(failed)?;
        Ok(Self { session, tokenizer })
    }

    /// sha256 over the model's files, so an index is only used with the model that made it.
    pub fn fingerprint(dir: &Path) -> Result<[u8; 32], MeaningError> {
        let mut hash = Sha256::new();
        for f in [MODEL_FILE, MODEL_DATA_FILE, TOKENIZER_FILE] {
            let path = dir.join(f);
            hash.update(std::fs::read(&path).map_err(|e| MeaningError::File(path, e))?);
        }
        Ok(hash.finalize().into())
    }

    /// Something a person said, to find verses with.
    pub fn said(&mut self, text: &str) -> Result<Vec<f32>, MeaningError> {
        Ok(self.embed(&[format!("{QUESTION}{text}")])?.remove(0))
    }

    /// Verses, to be found.
    pub fn verses<T: AsRef<str>>(&mut self, texts: &[T]) -> Result<Vec<Vec<f32>>, MeaningError> {
        self.embed(texts)
    }

    fn embed<T: AsRef<str>>(&mut self, texts: &[T]) -> Result<Vec<Vec<f32>>, MeaningError> {
        let mut rows: Vec<Vec<i64>> = Vec::with_capacity(texts.len());
        for t in texts {
            let encoded = self.tokenizer.encode(t.as_ref(), true).map_err(failed)?;
            rows.push(encoded.get_ids().iter().take(MAX_TOKENS).map(|&id| i64::from(id)).collect());
        }
        let width = rows.iter().map(Vec::len).max().unwrap_or(0);
        let (mut ids, mut mask) = (vec![0i64; rows.len() * width], vec![0i64; rows.len() * width]);
        for (i, row) in rows.iter().enumerate() {
            ids[i * width..][..row.len()].copy_from_slice(row);
            mask[i * width..][..row.len()].fill(1);
        }
        let shape = [rows.len(), width];
        let types = vec![0i64; ids.len()];
        let out = self
            .session
            .run(ort::inputs![
                "input_ids" => Tensor::from_array((shape, ids)).map_err(failed)?,
                "attention_mask" => Tensor::from_array((shape, mask)).map_err(failed)?,
                "token_type_ids" => Tensor::from_array((shape, types)).map_err(failed)?,
            ])
            .map_err(failed)?;
        let out = out.get("sentence_embedding").ok_or_else(|| failed("no sentence_embedding"))?;
        let (_, numbers) = out.try_extract_tensor::<f32>().map_err(failed)?;
        if numbers.len() != rows.len() * DIM {
            return Err(failed(format!("{} numbers for {} sentences", numbers.len(), rows.len())));
        }
        Ok(numbers.as_chunks::<DIM>().0.iter().map(|v| unit(v)).collect())
    }
}

fn unit(v: &[f32]) -> Vec<f32> {
    let len = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-9);
    v.iter().map(|x| x / len).collect()
}
