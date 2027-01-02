//! Optional embedded CPU detector. Keep SDK labels, weights and model limits here.
use super::{Category, Detection, Detector, Limits};
use newmean_pii::{Label, Redactor, Size, Span, Variant};
use spindle_nano::Engine;
use std::sync::OnceLock;

#[derive(Default)]
pub(super) struct Nano {
    model: OnceLock<Result<Engine, ()>>,
    #[cfg(test)]
    reference: Option<Redactor>,
}

impl Detector for Nano {
    fn limits(&self) -> Limits {
        Limits {
            block_bytes: 4096,
            overlap_bytes: 384,
            warm_workers: if cfg!(target_os = "android") { 2 } else { 6 },
        }
    }

    fn detect(&self, text: &str) -> Result<Vec<Detection>, ()> {
        #[cfg(test)]
        if let Some(sdk) = &self.reference {
            return sdk.detect(text).map(convert).map_err(|_| ());
        }
        self.engine()?.detect(text).map(convert).map_err(|_| ())
    }

    fn detect_batch(&self, texts: &[&str]) -> Result<Vec<Vec<Detection>>, ()> {
        #[cfg(test)]
        if self.reference.is_some() {
            return texts.iter().map(|text| self.detect(text)).collect();
        }
        self.engine()?
            .history(texts)
            .map(|batch| batch.into_iter().map(convert).collect())
            .map_err(|_| ())
    }
}

impl Nano {
    fn engine(&self) -> Result<&Engine, ()> {
        self.model
            .get_or_init(|| {
                Redactor::builder()
                    .size(Size::Nano)
                    .variant(Variant::Q4)
                    .build_from_bytes(
                        include_bytes!("../../../assets/privacy/model_q4.onnx"),
                        include_bytes!("../../../assets/privacy/tokenizer.web.json"),
                    )
                    .map_err(|_| ())
                    .and_then(|model| Engine::new(model).map_err(|_| ()))
            })
            .as_ref()
            .map_err(|_| ())
    }
}

fn convert(spans: Vec<Span>) -> Vec<Detection> {
    spans
        .into_iter()
        .filter_map(|span| {
            let category = match span.label {
                Label::Person | Label::PersonL2 => Category::Name,
                Label::Address => Category::Address,
                Label::Secret => Category::Secret,
                Label::Phone => Category::Phone,
                Label::Email => Category::Email,
                Label::Financial | Label::DateOfBirth | Label::Username => Category::Personal,
                Label::IdNumber => Category::IdNumber,
                _ => return None,
            };
            Some(Detection {
                range: span.range(),
                category,
            })
        })
        .collect()
}

#[cfg(test)]
impl Nano {
    pub(super) fn with_weights(model: Redactor) -> Self {
        Self {
            reference: Some(model),
            ..Default::default()
        }
    }
}
