//! Only catalog identifiers cross device boundaries. Install locations, model
//! addresses, credentials, host permissions and detection results stay local.
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Copy, Ord, PartialOrd, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Tool {
    Python,
    KeePass,
    Rust,
    Git,
    Ollama,
    LmStudio,
    ComfyUi,
    Codex,
    Claude,
}
pub(crate) type List = std::collections::BTreeSet<Tool>;

pub(crate) fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|c| c.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_only_builtin_identifiers() {
        let tools: List = serde_json::from_str(r#"["python","git","git","rust"]"#).unwrap();
        assert_eq!(tools.len(), 3);
        for bad in [
            r#"["D:/work/mail.kdbx"]"#,
            r#"[{"tool":"git","installer":"run this"}]"#,
            r#"["https://example.org/download"]"#,
            r#"["allow"]"#,
        ] {
            assert!(serde_json::from_str::<List>(bad).is_err());
        }
    }
}
