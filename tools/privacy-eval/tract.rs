//! Compatibility and per-token predictions for the original and fixed ONNX exports.
use std::{
    io::{self, BufRead},
    time::Instant,
};
use tract_onnx::prelude::*;
fn main() -> TractResult<()> {
    let path = std::env::args().nth(1).expect("model path");
    let plan = tract_onnx::onnx()
        .model_for_path(path)?
        .into_optimized()?
        .into_runnable()?;
    for line in io::stdin().lock().lines() {
        let mut ids: Vec<i64> = serde_json::from_str(&line?)?;
        let n = ids.len();
        assert!((1..=32).contains(&n));
        ids.resize(32, 1);
        let mut mask = vec![0i64; 32];
        mask[..n].fill(1);
        let ids = Tensor::from_shape(&[1, 32], &ids)?;
        let mask = Tensor::from_shape(&[1, 32], &mask)?;
        let start = Instant::now();
        let output = plan.run(tvec!(ids.into(), mask.into()))?;
        let ms = start.elapsed().as_secs_f64() * 1000.;
        assert_eq!(output[0].shape(), &[1, 32, 27]);
        let logits = output[0].to_plain_array_view::<f32>()?;
        let values: Vec<_> = logits.iter().take(n * 27).copied().collect();
        assert!(values.iter().all(|x| x.is_finite()));
        println!("{}", serde_json::json!({"logits":values,"ms":ms}));
    }
    Ok(())
}
