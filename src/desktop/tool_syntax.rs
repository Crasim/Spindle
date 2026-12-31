use super::{Color, egui, ink, muted};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Syntax {
    Plain,
    Json,
    Shell,
    PowerShell,
    Cmd,
    Python,
    JavaScript,
    Log,
    Config,
    Godot,
    Shader,
    Code,
}

impl Syntax {
    pub(super) fn for_file(path: &std::path::Path) -> Self {
        match crate::documents::extension(path).as_str() {
            "log" | "out" | "err" => Self::Log,
            "cfg" | "godot" | "tscn" | "tres" | "ini" | "import" | "toml" | "yaml" | "yml" => {
                Self::Config
            }
            "gd" => Self::Godot,
            "gdshader" | "gdshaderinc" | "glsl" | "frag" | "vert" | "hlsl" => Self::Shader,
            "rs" | "cs" | "c" | "cpp" | "h" | "hpp" | "java" | "go" | "kt" | "swift" => Self::Code,
            "json" | "jsonl" | "gltf" => Self::Json,
            "js" | "ts" | "jsx" | "tsx" | "cjs" | "mjs" => Self::JavaScript,
            "ps1" => Self::PowerShell,
            "sh" | "bash" => Self::Shell,
            "bat" | "cmd" => Self::Cmd,
            "py" => Self::Python,
            _ => Self::Plain,
        }
    }

    pub(super) fn label(self) -> Option<&'static str> {
        match self {
            Self::Plain => None,
            Self::Json => Some("JSON"),
            Self::Shell => Some("Shell"),
            Self::PowerShell => Some("PowerShell"),
            Self::Cmd => Some("Command Prompt"),
            Self::Python => Some("Python"),
            Self::JavaScript => Some("JavaScript"),
            Self::Log => Some("Log"),
            Self::Config => Some("Configuration"),
            Self::Godot => Some("GDScript"),
            Self::Shader => Some("Shader"),
            Self::Code => Some("Source"),
        }
    }

    pub(super) fn layout(self, text: &str, dark: bool) -> egui::text::LayoutJob {
        let mut job = egui::text::LayoutJob::default();
        let font = egui::FontId::monospace(12.);
        let mut append = |span: &str, tone: Tone| {
            job.append(
                span,
                0.,
                egui::TextFormat::simple(font.clone(), tone.color(dark)),
            );
        };
        if self == Self::Plain {
            append(text, Tone::Text);
            return job;
        }
        let (mut offset, mut start, mut current) = (0, 0, Tone::Text);
        while offset < text.len() {
            let (length, tone) = self.token(&text[offset..]);
            if tone != current {
                if start < offset {
                    append(&text[start..offset], current);
                }
                start = offset;
                current = tone;
            }
            offset += length;
        }
        append(&text[start..], current);
        job
    }

    fn token(self, text: &str) -> (usize, Tone) {
        let first = text.chars().next().unwrap();
        let hash_comment = matches!(
            self,
            Self::Shell | Self::PowerShell | Self::Python | Self::Godot | Self::Config
        );
        if self == Self::Config
            && first == '['
            && let Some(end) = text[1..]
                .find([']', '\n', '['])
                .map(|i| i + 1)
                .filter(|i| text.as_bytes()[*i] == b']')
        {
            return (end + 1, Tone::Key);
        }
        if (hash_comment && first == '#')
            || (self == Self::Config && first == ';')
            || (matches!(self, Self::JavaScript | Self::Shader | Self::Code)
                && text.starts_with("//"))
            || (self == Self::Cmd && text.starts_with("::"))
        {
            return (text.find('\n').unwrap_or(text.len()), Tone::Comment);
        }
        if self != Self::Log && (first == '"' || (self != Self::Json && first == '\'')) {
            let escape = match self {
                Self::PowerShell if first == '"' => Some('`'),
                Self::PowerShell | Self::Shell if first == '\'' => None,
                Self::Cmd => Some('^'),
                _ => Some('\\'),
            };
            let end = quoted_end(
                text,
                first,
                escape,
                self == Self::PowerShell && first == '\'',
            );
            let key = matches!(self, Self::Json | Self::Config)
                && text[end..].trim_start().starts_with([':', '=']);
            return (end, if key { Tone::Key } else { Tone::String });
        }
        let bytes = text.as_bytes();
        if first.is_ascii_digit() || (first == '-' && bytes.get(1).is_some_and(u8::is_ascii_digit))
        {
            let end = bytes
                .iter()
                .take_while(|&&byte| {
                    matches!(byte, b'0'..=b'9' | b'.' | b'-' | b'+' | b'e' | b'E' | b'_')
                })
                .count();
            return (end, Tone::Number);
        }
        if self != Self::Json && (first == '$' || (self == Self::Cmd && first == '%')) {
            let end = if first == '%' {
                text[1..].find('%').map_or(1, |i| i + 2)
            } else {
                1 + bytes[1..]
                    .iter()
                    .take_while(|b| {
                        b.is_ascii_alphanumeric() || matches!(b, b'_' | b':' | b'?' | b'@')
                    })
                    .count()
            };
            return (end, Tone::Key);
        }
        if matches!(self, Self::Shell | Self::PowerShell | Self::Cmd)
            && first == '-'
            && bytes
                .get(1)
                .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'-')
        {
            let end = bytes
                .iter()
                .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                .count();
            return (end, Tone::Key);
        }
        if first.is_ascii_alphabetic() || first == '_' {
            let end = bytes
                .iter()
                .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
                .count();
            let word = &text[..end];
            if self == Self::Config && text[end..].trim_start().starts_with(['=', ':']) {
                return (end, Tone::Key);
            }
            if self == Self::Log {
                let tone = match word.to_ascii_lowercase().as_str() {
                    "error" | "err" | "fatal" | "panic" | "failed" | "exception" | "critical" => {
                        Tone::Error
                    }
                    "warn" | "warning" | "deprecated" => Tone::Warning,
                    "ok" | "pass" | "passed" | "success" => Tone::String,
                    "info" | "debug" | "trace" | "notice" => Tone::Key,
                    _ => Tone::Text,
                };
                return (end, tone);
            }
            if self == Self::Cmd && word.eq_ignore_ascii_case("rem") {
                return (text.find('\n').unwrap_or(text.len()), Tone::Comment);
            }
            return (
                end,
                if keyword(self, word) {
                    Tone::Keyword
                } else {
                    Tone::Text
                },
            );
        }
        let punctuation = "{}[]():,=|&;<>".contains(first);
        (
            first.len_utf8(),
            if punctuation {
                Tone::Punctuation
            } else {
                Tone::Text
            },
        )
    }
}

fn quoted_end(text: &str, quote: char, escape: Option<char>, doubled_quote: bool) -> usize {
    let mut chars = text.char_indices().skip(1).peekable();
    while let Some((index, ch)) = chars.next() {
        if Some(ch) == escape {
            chars.next();
        } else if ch == quote {
            if doubled_quote && chars.peek().is_some_and(|(_, c)| *c == quote) {
                chars.next();
            } else {
                return index + ch.len_utf8();
            }
        }
    }
    text.len()
}

fn keyword(syntax: Syntax, word: &str) -> bool {
    match syntax {
        Syntax::Plain | Syntax::Log => false,
        Syntax::Config => matches!(
            word,
            "true" | "false" | "null" | "ExtResource" | "SubResource"
        ),
        Syntax::Godot | Syntax::Shader | Syntax::Code => matches!(
            word,
            "extends"
                | "class_name"
                | "class"
                | "func"
                | "fn"
                | "let"
                | "pub"
                | "use"
                | "mod"
                | "static"
                | "var"
                | "const"
                | "mut"
                | "signal"
                | "await"
                | "onready"
                | "export"
                | "return"
                | "match"
                | "enum"
                | "for"
                | "in"
                | "if"
                | "elif"
                | "else"
                | "while"
                | "pass"
                | "break"
                | "continue"
                | "null"
                | "true"
                | "false"
                | "and"
                | "or"
                | "not"
                | "as"
                | "is"
                | "self"
                | "void"
                | "int"
                | "float"
                | "bool"
                | "String"
                | "Array"
                | "Vector2"
                | "Vector3"
                | "struct"
                | "uniform"
                | "shader_type"
                | "render_mode"
                | "varying"
                | "fragment"
                | "vertex"
                | "discard"
                | "vec2"
                | "vec3"
                | "vec4"
                | "mat3"
                | "mat4"
                | "sampler2D"
                | "public"
                | "private"
                | "new"
        ),
        Syntax::Json => matches!(word, "true" | "false" | "null"),
        Syntax::Python => matches!(
            word,
            "True"
                | "False"
                | "None"
                | "def"
                | "class"
                | "import"
                | "from"
                | "as"
                | "return"
                | "if"
                | "elif"
                | "else"
                | "for"
                | "while"
                | "in"
                | "try"
                | "except"
                | "with"
                | "yield"
                | "raise"
                | "async"
                | "await"
        ),
        Syntax::JavaScript => matches!(
            word,
            "true"
                | "false"
                | "null"
                | "undefined"
                | "const"
                | "let"
                | "var"
                | "function"
                | "return"
                | "new"
                | "if"
                | "else"
                | "for"
                | "while"
                | "throw"
                | "try"
                | "catch"
                | "async"
                | "await"
        ),
        Syntax::Shell | Syntax::PowerShell | Syntax::Cmd => [
            "if", "else", "then", "fi", "for", "foreach", "in", "do", "done", "function", "param",
            "return", "exit", "set", "export", "echo", "cd", "call",
        ]
        .iter()
        .any(|keyword| word.eq_ignore_ascii_case(keyword)),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tone {
    Error,
    Warning,
    Text,
    Key,
    String,
    Number,
    Keyword,
    Punctuation,
    Comment,
}

impl Tone {
    fn color(self, dark: bool) -> Color {
        let (dark_rgb, light_rgb) = match self {
            Self::Error => ([255, 124, 124], [180, 23, 38]),
            Self::Warning => ([255, 212, 93], [147, 87, 0]),
            Self::Text => return ink(),
            Self::Punctuation => return muted(),
            Self::Key => ([137, 200, 246], [16, 83, 137]),
            Self::String => ([166, 213, 144], [46, 100, 40]),
            Self::Number => ([243, 184, 123], [140, 66, 21]),
            Self::Keyword => ([215, 177, 245], [114, 54, 148]),
            Self::Comment => ([163, 174, 173], [82, 98, 96]),
        };
        let [r, g, b] = if dark { dark_rgb } else { light_rgb };
        Color::from_rgb(r, g, b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_colors_keys_values_and_literals_in_each_theme() {
        let text = r#"{"path":"a\"🧪.txt","start":-12,"active":true}"#;
        for dark in [true, false] {
            let job = Syntax::Json.layout(text, dark);
            assert_eq!(job.text, text);
            for (token, tone) in [
                (r#""path""#, Tone::Key),
                (r#""a\"🧪.txt""#, Tone::String),
                ("-12", Tone::Number),
                ("true", Tone::Keyword),
            ] {
                assert!(
                    job.sections
                        .iter()
                        .any(|s| &job.text[s.byte_range.clone()] == token
                            && s.format.color == tone.color(dark)),
                    "Missing style for {token}"
                );
            }
        }
    }

    #[test]
    fn powershell_highlights_flags_and_quotes_without_treating_quoted_hashes_as_comments() {
        let text = "Get-Content -LiteralPath 'a''#b.txt'\n$limit = 50 # cap";
        let job = Syntax::PowerShell.layout(text, true);
        assert_eq!(job.text, text);
        for (token, tone) in [
            ("-LiteralPath", Tone::Key),
            ("'a''#b.txt'", Tone::String),
            ("$limit", Tone::Key),
            ("# cap", Tone::Comment),
        ] {
            assert!(
                job.sections
                    .iter()
                    .any(|s| &job.text[s.byte_range.clone()] == token
                        && s.format.color == tone.color(true)),
                "Missing style for {token}"
            );
        }
    }
}
