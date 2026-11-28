use anyhow::{Result, ensure};
use flate2::{Compression, read::ZlibDecoder, write::ZlibEncoder};
use std::io::{Read, Write};

/// Small or already compressed payloads can travel as-is.
pub(super) fn deflate(plain: &[u8]) -> Result<Option<Vec<u8>>> {
    if plain.len() < 512 {
        return Ok(None);
    }
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(plain)?;
    let compressed = encoder.finish()?;
    Ok((compressed.len() + 32 < plain.len()).then_some(compressed))
}

pub(super) fn inflate(compressed: &[u8], max: usize) -> Result<Vec<u8>> {
    let mut plain = Vec::new();
    ZlibDecoder::new(compressed)
        .take((max + 1) as u64)
        .read_to_end(&mut plain)?;
    ensure!(
        plain.len() <= max,
        "Decompressed sync data exceeds the size limit"
    );
    Ok(plain)
}

#[test]
fn compressed_sync_data_respects_the_decoded_limit() {
    let data = vec![17; 4096];
    let compressed = deflate(&data).unwrap().unwrap();
    assert!(compressed.len() < 128);
    assert_eq!(inflate(&compressed, data.len()).unwrap(), data);
    assert!(inflate(&compressed, data.len() - 1).is_err());
}
