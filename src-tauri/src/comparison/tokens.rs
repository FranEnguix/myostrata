//! Structural fingerprints of declarations: their tokens without comments or
//! whitespace, with the declaration's own name normalized, for matching
//! renamed or relocated declarations.

use std::collections::{HashMap, HashSet};

use crate::analysis::parse::SourceLanguage;

/// Declarations longer than this are matched by exact fingerprint only.
pub const MAX_SIMILARITY_TOKENS: usize = 2000;

/// Stands for the declaration's own name in a fingerprint.
const SELF_NAME: &str = "\u{0}self";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Identifier,
    Number,
    Text,
    Punctuation,
}

/// A declaration's token sequence, interned.
#[derive(Debug, Clone)]
pub struct Fingerprint {
    pub tokens: Vec<u32>,
    /// Identifiers, numbers and literals (not punctuation).
    pub meaningful: usize,
    /// Identifiers that can anchor a match: not keywords, not the own name,
    /// at least three characters.
    pub anchors: HashSet<u32>,
}

/// Interns token text so that sequences compare as integers.
#[derive(Default)]
pub struct Interner {
    ids: HashMap<String, u32>,
}

impl Interner {
    fn id(&mut self, text: &str) -> u32 {
        if let Some(&id) = self.ids.get(text) {
            return id;
        }
        let id = u32::try_from(self.ids.len()).unwrap_or(u32::MAX);
        self.ids.insert(text.to_owned(), id);
        id
    }

    /// The fingerprint of a declaration's source.
    pub fn fingerprint(
        &mut self,
        text: &[u8],
        language: SourceLanguage,
        own_name: &str,
    ) -> Fingerprint {
        let text = String::from_utf8_lossy(text);
        let keywords = keywords(language);
        let mut tokens = Vec::new();
        let mut meaningful = 0;
        let mut anchors = HashSet::new();
        for (kind, token) in lex(&text, language) {
            let normalized = if kind == Kind::Identifier && token == own_name {
                SELF_NAME
            } else {
                token
            };
            let id = self.id(normalized);
            if kind != Kind::Punctuation {
                meaningful += 1;
            }
            if kind == Kind::Identifier
                && normalized != SELF_NAME
                && token.chars().count() >= 3
                && !keywords.contains(&token)
            {
                anchors.insert(id);
            }
            tokens.push(id);
        }
        Fingerprint {
            tokens,
            meaningful,
            anchors,
        }
    }
}

/// `2 * LCS / (len a + len b)`, or `None` when an upper bound shows it
/// cannot reach `threshold`. `budget` is charged for the comparison table
/// and the result is `None` once it is exhausted.
pub fn similarity(a: &[u32], b: &[u32], threshold: f64, budget: &mut u64) -> Option<f64> {
    let total = (a.len() + b.len()) as f64;
    if total == 0.0 {
        return None;
    }
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    if 2.0 * short.len() as f64 / total < threshold {
        return None;
    }
    // Shared tokens bound the common subsequence from above.
    let mut counts: HashMap<u32, i64> = HashMap::new();
    for token in short {
        *counts.entry(*token).or_default() += 1;
    }
    let mut shared = 0i64;
    for token in long {
        if let Some(count) = counts.get_mut(token) {
            if *count > 0 {
                *count -= 1;
                shared += 1;
            }
        }
    }
    if 2.0 * shared as f64 / total < threshold {
        return None;
    }
    let cells = (short.len() as u64).saturating_mul(long.len() as u64);
    if cells > *budget {
        *budget = 0;
        return None;
    }
    *budget -= cells;
    let mut previous = vec![0u32; short.len() + 1];
    let mut current = vec![0u32; short.len() + 1];
    for token in long {
        for (j, other) in short.iter().enumerate() {
            current[j + 1] = if token == other {
                previous[j] + 1
            } else {
                current[j].max(previous[j + 1])
            };
        }
        std::mem::swap(&mut previous, &mut current);
    }
    Some(2.0 * f64::from(previous[short.len()]) / total)
}

fn lex(text: &str, language: SourceLanguage) -> Vec<(Kind, &str)> {
    let bytes = text.as_bytes();
    let hash_comments = language == SourceLanguage::Python;
    let slash_comments = !hash_comments;
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        let next = bytes.get(i + 1).copied();
        if c.is_ascii_whitespace() {
            i += 1;
        } else if (hash_comments && c == b'#')
            || (slash_comments && c == b'/' && next == Some(b'/'))
        {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
        } else if slash_comments && c == b'/' && next == Some(b'*') {
            i += 2;
            while i < bytes.len() && !(bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/')) {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
        } else if c == b'_' || c == b'$' || c.is_ascii_alphabetic() || c >= 0x80 {
            let start = i;
            while i < bytes.len()
                && (bytes[i] == b'_'
                    || bytes[i] == b'$'
                    || bytes[i].is_ascii_alphanumeric()
                    || bytes[i] >= 0x80)
            {
                i += 1;
            }
            out.push((Kind::Identifier, &text[start..i]));
        } else if c.is_ascii_digit() {
            let start = i;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'.' || bytes[i] == b'_')
            {
                i += 1;
            }
            out.push((Kind::Number, &text[start..i]));
        } else if c == b'"' || c == b'`' || (c == b'\'' && !is_lifetime(bytes, i, language)) {
            let start = i;
            i += 1;
            while i < bytes.len() && bytes[i] != c {
                if bytes[i] == b'\\' {
                    i += 1;
                }
                i += 1;
            }
            i = (i + 1).min(bytes.len());
            out.push((Kind::Text, &text[start..i]));
        } else {
            let width = text[i..].chars().next().map_or(1, char::len_utf8);
            out.push((Kind::Punctuation, &text[i..i + width]));
            i += width;
        }
    }
    out
}

/// A Rust lifetime (`'a`) rather than a character literal (`'a'`).
fn is_lifetime(bytes: &[u8], at: usize, language: SourceLanguage) -> bool {
    if language != SourceLanguage::Rust {
        return false;
    }
    let mut end = at + 1;
    while end < bytes.len() && (bytes[end] == b'_' || bytes[end].is_ascii_alphanumeric()) {
        end += 1;
    }
    end > at + 1 && bytes.get(end) != Some(&b'\'')
}

fn keywords(language: SourceLanguage) -> &'static [&'static str] {
    match language {
        SourceLanguage::Rust => &[
            "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum",
            "extern", "false", "for", "impl", "in", "let", "loop", "match", "mod", "move", "mut",
            "pub", "ref", "return", "self", "Self", "static", "struct", "super", "trait", "true",
            "type", "unsafe", "use", "where", "while", "Option", "Result", "Some", "None", "Ok",
            "Err", "Vec", "String", "Box",
        ],
        SourceLanguage::Python => &[
            "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del",
            "elif", "else", "except", "False", "finally", "for", "from", "global", "if", "import",
            "in", "is", "lambda", "None", "nonlocal", "not", "or", "pass", "raise", "return",
            "self", "True", "try", "while", "with", "yield", "int", "str", "float", "bool", "list",
            "dict", "set", "tuple",
        ],
        SourceLanguage::JavaScript | SourceLanguage::TypeScript => &[
            "abstract",
            "any",
            "as",
            "async",
            "await",
            "boolean",
            "break",
            "case",
            "catch",
            "class",
            "const",
            "constructor",
            "continue",
            "declare",
            "default",
            "delete",
            "do",
            "else",
            "enum",
            "export",
            "extends",
            "false",
            "finally",
            "for",
            "from",
            "function",
            "get",
            "if",
            "implements",
            "import",
            "in",
            "instanceof",
            "interface",
            "let",
            "namespace",
            "never",
            "new",
            "null",
            "number",
            "of",
            "private",
            "protected",
            "public",
            "readonly",
            "return",
            "set",
            "static",
            "string",
            "super",
            "switch",
            "this",
            "throw",
            "true",
            "try",
            "type",
            "typeof",
            "undefined",
            "unknown",
            "var",
            "void",
            "while",
            "yield",
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignores_comments_whitespace_and_the_own_name() {
        let mut interner = Interner::default();
        let a = interner.fingerprint(
            b"pub struct Old { /* note */ id: u32, // trailing\n name: String }",
            SourceLanguage::Rust,
            "Old",
        );
        let b = interner.fingerprint(
            b"pub struct New {\n    id: u32,\n    name: String,\n}",
            SourceLanguage::Rust,
            "New",
        );
        // Only the trailing comma differs.
        assert_eq!(a.tokens.len() + 1, b.tokens.len());
        let mut budget = u64::MAX;
        let score = similarity(&a.tokens, &b.tokens, 0.5, &mut budget).unwrap();
        assert!(score > 0.95, "{score}");
        assert!(a.anchors.contains(&interner.id("name")));
        assert!(!a.anchors.contains(&interner.id("pub")));
    }

    #[test]
    fn lexes_strings_lifetimes_and_python_comments() {
        let tokens: Vec<&str> = lex("fn f<'a>(x: &'a str) -> char { 'x' }", SourceLanguage::Rust)
            .into_iter()
            .map(|(_, t)| t)
            .collect();
        assert!(tokens.contains(&"'x'"));
        assert!(!tokens.iter().any(|t| t.starts_with("'a>")));
        let python: Vec<&str> = lex("x = 'a # b'  # comment\n", SourceLanguage::Python)
            .into_iter()
            .map(|(_, t)| t)
            .collect();
        assert_eq!(python, ["x", "=", "'a # b'"]);
    }

    #[test]
    fn similarity_is_bounded_and_budgeted() {
        let mut budget = u64::MAX;
        assert_eq!(
            similarity(&[1, 2, 3, 4], &[1, 2, 3, 4], 0.85, &mut budget),
            Some(1.0)
        );
        assert_eq!(
            similarity(&[1, 2, 3, 4], &[5, 6, 7, 8], 0.85, &mut budget),
            None
        );
        let mut small = 3;
        assert_eq!(similarity(&[1, 2, 3], &[1, 2, 3], 0.5, &mut small), None);
        assert_eq!(small, 0);
    }
}
