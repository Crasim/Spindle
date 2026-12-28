//! Only store normalized precision labels. Never display arbitrary server fields,
//! model paths or digests in a shared thread.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::hash::{DefaultHasher, Hash, Hasher};

// Numeric positions 0..=42 correspond to llama_ftype (NOT the tensor type).
// Slots that were removed upstream deliberately remain empty.
const GGUF: &[&str] = &[
    "F32",
    "F16",
    "Q4_0",
    "Q4_1",
    "",
    "",
    "",
    "Q8_0",
    "Q5_0",
    "Q5_1",
    "Q2_K",
    "Q3_K_S",
    "Q3_K_M",
    "Q3_K_L",
    "Q4_K_S",
    "Q4_K_M",
    "Q5_K_S",
    "Q5_K_M",
    "Q6_K",
    "IQ2_XXS",
    "IQ2_XS",
    "Q2_K_S",
    "IQ3_XS",
    "IQ3_XXS",
    "IQ1_S",
    "IQ4_NL",
    "IQ3_S",
    "IQ3_M",
    "IQ2_S",
    "IQ2_M",
    "IQ4_XS",
    "IQ1_M",
    "BF16",
    "",
    "",
    "",
    "TQ1_0",
    "TQ2_0",
    "MXFP4_MOE",
    "NVFP4",
    "Q1_0",
    "Q2_0",
    "F8_E4M3",
];
const OTHER: &[&str] = &[
    "PTQ1_0",
    "MXFP4",
    "FP4",
    "FP8",
    "FP8_E4M3",
    "FP8_E5M2",
    "FP8_E4M3FN",
    "INT8",
    "INT4",
    "NF4",
    "AWQ",
    "GPTQ",
    "EXL2",
    "BITSANDBYTES",
    "HQQ",
    "AQLM",
    "W4A16",
    "W8A8",
    "W8A16",
    "Q8_1",
    "Q8_K",
    "Q4_K",
    "Q5_K",
    "Q3_K",
    "Q4_0_4_4",
    "Q4_0_4_8",
    "Q4_0_8_8",
];

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize)]
#[serde(transparent)]
struct Format(&'static str);

// Resolve serialized labels back to the built-in vocabulary. No reference
// to the temporary settings JSON can be stored in a long-lived model cache.
impl<'de> Deserialize<'de> for Format {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::parse(&s).ok_or_else(|| serde::de::Error::custom("unknown precision"))
    }
}

impl Format {
    fn parse(s: &str) -> Option<Self> {
        if s.len() > 48 {
            return None;
        }
        let s = s
            .trim()
            .to_ascii_uppercase()
            .replace(" - ", "_")
            .replace(['-', ' '], "_");
        let canonical = match s.as_str() {
            "HALF" | "FLOAT16" | "FP16" => "F16",
            "FLOAT32" | "FP32" => "F32",
            "BFLOAT16" => "BF16",
            "Q4_K_MEDIUM" => "Q4_K_M",
            "Q4_K_SMALL" => "Q4_K_S",
            "Q5_K_MEDIUM" => "Q5_K_M",
            _ => &s,
        };
        GGUF.iter()
            .chain(OTHER)
            .find(|&&v| !v.is_empty() && v == canonical)
            .copied()
            .map(Self)
    }

    fn from_name(name: &str) -> Option<Self> {
        // Only complete delimited tokens. Never turn a parameter count (4B)
        // or a directory name into a precision. Ambiguous aliases are unknown.
        let base = name.rsplit(['/', '\\']).next()?;
        if base.len() > 512 {
            return None;
        }
        let pieces: Vec<_> = base
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|s| !s.is_empty())
            .collect();
        let mut matched = None;
        let mut i = 0;
        while i < pieces.len() {
            let mut consumed = 1;
            for count in (1..=(pieces.len() - i).min(4)).rev() {
                if let Some(label) = Self::parse(&pieces[i..i + count].join("_")) {
                    if matched.is_some_and(|v| v != label) {
                        return None;
                    }
                    matched = Some(label);
                    consumed = count;
                    break;
                }
            }
            i += consumed;
        }
        matched
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Quantization {
    weights: Option<Format>,
    bits: Option<u8>,
    inferred: bool,
    k: Option<Format>,
    v: Option<Format>,
    // Equality within this process suffices for the learning cache.
    #[serde(skip)]
    revision: Option<u64>,
}

impl Quantization {
    pub(crate) fn empty(&self) -> bool {
        *self == Self::default()
    }

    pub(crate) fn read(value: &Value) -> Self {
        let first = |paths: &[&str]| {
            paths
                .iter()
                .find_map(|p| Format::parse(value.pointer(p)?.as_str()?))
        };
        let weights = first(&[
            "/details/quantization_level",
            "/quantization_level",
            "/quantization/name",
            "/quantization",
            "/weight_quantization",
            "/quantization_config/quant_method",
            "/quantization/quant_method",
            "/quant_method",
            "/model_info/quantization_level",
            "/model_info/quantization",
            "/meta/quantization",
            "/metadata/quantization",
            "/config/quantization/name",
            "/config/quantization",
            "/config/quantization_level",
        ])
        .or_else(|| {
            let n = [
                "/model_info/general.file_type",
                "/general.file_type",
                "/meta/general.file_type",
            ]
            .iter()
            .find_map(|path| {
                let v = value.pointer(path)?;
                v.as_u64().or_else(|| v.as_str()?.parse().ok())
            })?;
            if n == 143 {
                return Some(Format("PTQ1_0"));
            }
            GGUF.get(usize::try_from(n).ok()?)
                .filter(|s| !s.is_empty())
                .copied()
                .map(Format)
        })
        .or_else(|| first(&["/weight_dtype", "/weights_dtype"]));
        let bits = [
            "/quantization/bits_per_weight",
            "/quantization/bits",
            "/quantization_config/bits",
            "/weight_bits",
        ]
        .iter()
        .find_map(|path| {
            let v = value.pointer(path)?;
            let n = v.as_f64().or_else(|| v.as_str()?.parse().ok())?;
            (n.fract() == 0. && (1.0..=32.0).contains(&n)).then_some(n as u8)
        });
        let shared = first(&[
            "/kv_cache_type",
            "/kv_cache_dtype",
            "/kv_cache_quantization",
            "/kv_cache/dtype",
            "/config/kv_cache_type",
            "/config/kv_cache_dtype",
            "/options/kv_cache_type",
        ]);
        let k = first(&[
            "/cache_type_k",
            "/kv_cache_type_k",
            "/kv_cache/k",
            "/config/cache_type_k",
            "/options/cache_type_k",
        ])
        .or(shared);
        let v = first(&[
            "/cache_type_v",
            "/kv_cache_type_v",
            "/kv_cache/v",
            "/config/cache_type_v",
            "/options/cache_type_v",
        ])
        .or(shared);
        let revision = [
            "digest",
            "sha256",
            "model_hash",
            "model_revision",
            "revision",
        ]
        .into_iter()
        .find_map(|key| {
            value[key]
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 256)
        })
        .map(|s| {
            let mut h = DefaultHasher::new();
            s.hash(&mut h);
            h.finish()
        });
        let mut result = Self {
            weights,
            bits,
            k,
            v,
            revision,
            inferred: false,
        };
        for key in ["filename", "model_path", "file_name"] {
            if let Some(name) = value[key].as_str() {
                result = result.with_name(name);
            }
        }
        result
    }

    pub(crate) fn with_name(mut self, name: &str) -> Self {
        if self.weights.is_none() && self.bits.is_none() {
            self.weights = Format::from_name(name);
            self.inferred = self.weights.is_some();
        }
        self
    }

    // Call in decreasing order of authority: loaded instance, catalog, name.
    pub(crate) fn fallback(mut self, other: Self) -> Self {
        if self
            .revision
            .zip(other.revision)
            .is_some_and(|(a, b)| a != b)
        {
            return self;
        }
        if (self.weights.is_none() && self.bits.is_none())
            || (self.inferred
                && !other.inferred
                && (other.weights.is_some() || other.bits.is_some()))
        {
            self.weights = other.weights;
            self.bits = other.bits;
            self.inferred = other.inferred;
        } else if self.weights == other.weights {
            self.bits = self.bits.or(other.bits);
        }
        self.k = self.k.or(other.k);
        self.v = self.v.or(other.v);
        self.revision = self.revision.or(other.revision);
        self
    }

    pub(crate) fn summary(self) -> String {
        let mut weights = match (self.weights, self.bits) {
            (
                Some(Format(method @ ("AWQ" | "GPTQ" | "BITSANDBYTES" | "HQQ" | "EXL2"))),
                Some(bits),
            ) => format!("{method} {bits}-bit"),
            (Some(label), _) => label.0.to_owned(),
            (None, Some(bits)) => format!("{bits}-bit"),
            _ => "unreported".to_owned(),
        };
        if self.inferred {
            weights.push_str(" (from name)");
        }
        let cache = match (self.k, self.v) {
            (None, None) => "unreported".to_owned(),
            (Some(k), Some(v)) if k == v => k.0.to_owned(),
            (k, v) => format!(
                "K {} / V {}",
                k.map_or("?", |s| s.0),
                v.map_or("?", |s| s.0)
            ),
        };
        format!("Weights {weights} · KV cache {cache}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn common_metadata_and_gguf_are_not_tensor_ids() {
        for row in [
            json!({"details":{"quantization_level":"Q4_K_M"}}),
            json!({"quantization":{"name":"q4_k_m","bits_per_weight":4}}),
            json!({"model_info":{"general.file_type":15}}),
            json!({"meta":{"quantization":"Q4_K - Medium"}}),
        ] {
            let value = Quantization::read(&row).with_name("model:Q8_0");
            assert_eq!(value.summary(), "Weights Q4_K_M · KV cache unreported");
            assert_eq!(
                serde_json::from_value::<Quantization>(json!(value)).unwrap(),
                value
            );
        }
        for row in [
            json!({"model_info":{"general.quantization_version":2}}),
            json!({"model_info":{"general.file_type":1024}}),
            json!({"dtype":"float16","architecture":"qwen4","size":4_200_000_000_u64}),
        ] {
            assert!(Quantization::read(&row).with_name("Qwen4-4B").empty());
        }
        assert_eq!(
            Quantization::read(&json!({"quantization_config":{"quant_method":"GPTQ","bits":4}}))
                .summary(),
            "Weights GPTQ 4-bit · KV cache unreported"
        );
        assert_eq!(
            Quantization::read(&json!({"quantization":{"bits_per_weight":4}})).summary(),
            "Weights 4-bit · KV cache unreported"
        );
    }

    #[test]
    fn names_are_weak_evidence_and_cache_precision_is_independent() {
        for name in [
            "qwen4:35b-a3b-q4_K_M",
            "dir/model-Q4-K-M-00001-of-00002.gguf",
        ] {
            let hint = Quantization::default().with_name(name);
            assert_eq!(
                hint.summary(),
                "Weights Q4_K_M (from name) · KV cache unreported"
            );
            let live = Quantization::read(&json!({"cache_type_k":"f16","cache_type_v":"q8_0"}));
            assert_eq!(
                live.fallback(hint).summary(),
                "Weights Q4_K_M (from name) · KV cache K F16 / V Q8_0"
            );
        }
        for name in [
            "models/Q8_0/family:4b",
            "notQ4_K_M",
            "q4_k_m-Q8_0",
            "unknown",
        ] {
            assert!(Quantization::default().with_name(name).empty());
        }
        let from_file = Quantization::read(&json!({"model_path":"/private/model-Q6_K.gguf"}));
        let exact = Quantization::read(&json!({"quantization":"bf16","kv_cache_dtype":"FP8"}));
        assert_eq!(
            from_file.fallback(exact).summary(),
            "Weights BF16 · KV cache FP8"
        );
    }

    #[test]
    fn changed_revision_does_not_inherit_stale_precision() {
        let a = Quantization::read(&json!({"digest":"first","quantization":"Q6_K"}));
        let b = Quantization::read(&json!({"digest":"replacement"}));
        assert_eq!(b.fallback(a), b);
        assert!(!serde_json::to_string(&b).unwrap().contains("replacement"));
        assert_eq!(b.summary(), "Weights unreported · KV cache unreported");
    }
}
