//! One JSON array of input token IDs per line. No sampling or shared prompt cache.
use anyhow::{Context, Result, ensure};
use candle_core::{Device, Tensor, quantized::gguf_file};
use candle_transformers::models::quantized_qwen2::ModelWeights;
use serde_json::json;
use std::{
    fs::File,
    io::{self, BufRead},
    time::Instant,
};

fn main() -> Result<()> {
    let start = Instant::now();
    let mut file = File::open(
        std::env::args()
            .nth(1)
            .context("expected Qwen2 GGUF path")?,
    )?;
    let config = gguf_file::Content::read(&mut file)?;
    let mut weights = ModelWeights::from_gguf(config, &mut file, &Device::Cpu)?;
    println!("{}", json!({"load_ms":start.elapsed().as_secs_f64()*1000.}));
    for line in io::stdin().lock().lines() {
        let ids: Vec<u32> = serde_json::from_str(&line?)?;
        ensure!(!ids.is_empty() && ids.len() <= 1024, "input length");
        weights.clear_kv_cache();
        let start = Instant::now();
        let x = Tensor::from_slice(&ids, (1, ids.len()), &Device::Cpu)?;
        let logits = weights.forward(&x, 0)?;
        let id = logits.argmax(1)?.to_vec1::<u32>()?[0];
        println!(
            "{}",
            json!({"token":id,"ms":start.elapsed().as_secs_f64()*1000.})
        );
    }
    Ok(())
}
