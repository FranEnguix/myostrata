//! Helpers shared by the language extractors: node text, source spans,
//! deterministic identifiers and documentation cleanup.

use std::collections::HashMap;

use tree_sitter::Node;

use super::model::{Completeness, FileModel, Member, Reference, ReferenceKind, SourceSpan};

/// State shared while extracting one file.
pub struct Context<'a> {
    pub src: Source<'a>,
    /// The file's path as an identifier prefix.
    pub path_id: String,
    pub model: FileModel,
    ids: Occurrences,
}

impl<'a> Context<'a> {
    pub fn new(src: Source<'a>, path_id: String, model: FileModel) -> Self {
        Self {
            src,
            path_id,
            model,
            ids: Occurrences::default(),
        }
    }

    /// A unique identifier for a declaration inside `parent` (or at file
    /// level).
    pub fn symbol_id(&mut self, parent: Option<&str>, tag: &str, name: &str) -> String {
        let base = match parent {
            Some(parent) => format!("{parent}/{}", tagged(tag, name)),
            None => format!("{}#{}", self.path_id, tagged(tag, name)),
        };
        self.ids.unique(base)
    }

    pub fn reference(
        &mut self,
        from: &str,
        member: Option<&str>,
        kind: ReferenceKind,
        path: Vec<String>,
        node: Node<'_>,
    ) {
        if path.is_empty() {
            return;
        }
        let span = self.src.exact_span(node);
        self.model.references.push(Reference {
            from: from.to_owned(),
            member: member.map(str::to_owned),
            kind,
            path,
            span,
        });
    }
}

/// Members of one owner, with unique identifiers.
#[derive(Default)]
pub struct Members {
    pub list: Vec<Member>,
    ids: Occurrences,
}

impl Members {
    /// The identifier the next member with this kind tag and name receives.
    pub fn next_id(&mut self, tag: &str, name: &str) -> String {
        self.ids.unique(tagged(tag, name))
    }
}

/// A file being extracted: its text, byte-offset line index and file number.
pub struct Source<'a> {
    pub text: &'a str,
    pub file: u32,
    line_starts: Vec<usize>,
}

impl<'a> Source<'a> {
    pub fn new(text: &'a str, file: u32) -> Self {
        let mut line_starts = vec![0];
        line_starts.extend(
            text.bytes()
                .enumerate()
                .filter(|&(_, byte)| byte == b'\n')
                .map(|(index, _)| index + 1),
        );
        Self {
            text,
            file,
            line_starts,
        }
    }

    pub fn text(&self, node: Node<'_>) -> &'a str {
        self.text.get(node.byte_range()).unwrap_or("")
    }

    /// The node's text with runs of whitespace collapsed to one space.
    pub fn collapsed(&self, node: Node<'_>) -> String {
        collapse(self.text(node))
    }

    /// 1-based line of a byte offset.
    fn line_of(&self, offset: usize) -> u32 {
        let line = self.line_starts.partition_point(|&start| start <= offset);
        u32::try_from(line).unwrap_or(u32::MAX)
    }

    /// The span of `start..end`, extended back over the indentation when only
    /// whitespace precedes `start` on its line.
    pub fn span(&self, start: usize, end: usize) -> SourceSpan {
        let start = self.line_start_if_indented(start);
        let end = end.max(start);
        let start_line = self.line_of(start);
        let end_line = if end > start {
            self.line_of(end - 1)
        } else {
            start_line
        };
        SourceSpan {
            file: self.file,
            start: offset_u32(start),
            end: offset_u32(end),
            start_line,
            end_line,
        }
    }

    pub fn node_span(&self, node: Node<'_>) -> SourceSpan {
        self.span(node.start_byte(), node.end_byte())
    }

    /// The exact span of a node, without extending over indentation. Used for
    /// reference evidence.
    pub fn exact_span(&self, node: Node<'_>) -> SourceSpan {
        let (start, end) = (node.start_byte(), node.end_byte());
        SourceSpan {
            file: self.file,
            start: offset_u32(start),
            end: offset_u32(end),
            start_line: self.line_of(start),
            end_line: if end > start {
                self.line_of(end - 1)
            } else {
                self.line_of(start)
            },
        }
    }

    fn line_start_if_indented(&self, start: usize) -> usize {
        let line = self.line_of(start) as usize;
        let line_start = self.line_starts.get(line.saturating_sub(1)).copied();
        match line_start {
            Some(line_start)
                if line_start <= start
                    && self
                        .text
                        .get(line_start..start)
                        .is_some_and(|prefix| prefix.bytes().all(|b| b == b' ' || b == b'\t')) =>
            {
                line_start
            }
            _ => start,
        }
    }
}

fn offset_u32(offset: usize) -> u32 {
    u32::try_from(offset).unwrap_or(u32::MAX)
}

pub fn completeness(node: Node<'_>) -> Completeness {
    if node.has_error() {
        Completeness::Partial
    } else {
        Completeness::Complete
    }
}

/// Collapses runs of whitespace to one space and trims the ends.
pub fn collapse(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for word in text.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}

/// Named children of `node` in order.
pub fn named_children<'t>(node: Node<'t>) -> Vec<Node<'t>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).collect()
}

/// All children of `node` in order, including anonymous tokens.
pub fn children<'t>(node: Node<'t>) -> Vec<Node<'t>> {
    let mut cursor = node.walk();
    node.children(&mut cursor).collect()
}

/// Pushes named children onto a traversal stack so that they pop in source
/// order.
pub fn push_children<'t>(stack: &mut Vec<Node<'t>>, node: Node<'t>) {
    let start = stack.len();
    let mut cursor = node.walk();
    stack.extend(node.named_children(&mut cursor));
    stack[start..].reverse();
}

/// Escapes characters that separate identifier components, so different
/// names can never produce the same identifier.
pub fn escape_component(text: &str, out: &mut String) {
    for ch in text.chars() {
        match ch {
            '%' | '/' | '#' | ':' | '~' => push_percent(out, ch),
            ch if ch.is_control() => push_percent(out, ch),
            ch => out.push(ch),
        }
    }
}

fn push_percent(out: &mut String, ch: char) {
    let mut buffer = [0; 4];
    for byte in ch.encode_utf8(&mut buffer).bytes() {
        out.push_str(&format!("%{byte:02X}"));
    }
}

/// A repository path as an identifier prefix: `/` is kept, invalid UTF-8 and
/// separator characters are percent-escaped.
pub fn path_component(path: &[u8]) -> String {
    let mut out = String::with_capacity(path.len());
    for chunk in path.utf8_chunks() {
        for ch in chunk.valid().chars() {
            match ch {
                '%' | '#' | '~' => push_percent(&mut out, ch),
                ch if ch.is_control() => push_percent(&mut out, ch),
                ch => out.push(ch),
            }
        }
        for byte in chunk.invalid() {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Assigns occurrence numbers to repeated identifiers: the first keeps the
/// base, later ones get `~2`, `~3`, … in source order.
#[derive(Default)]
pub struct Occurrences {
    seen: HashMap<String, u32>,
}

impl Occurrences {
    pub fn unique(&mut self, base: String) -> String {
        let count = self.seen.entry(base.clone()).or_insert(0);
        *count += 1;
        if *count == 1 {
            base
        } else {
            format!("{base}~{count}")
        }
    }
}

/// `tag:name` with the name escaped.
pub fn tagged(tag: &str, name: &str) -> String {
    let mut out = String::with_capacity(tag.len() + name.len() + 1);
    out.push_str(tag);
    out.push(':');
    escape_component(name, &mut out);
    out
}

/// Removes the common indentation of `lines` and trims blank lines at both
/// ends.
pub fn dedent(lines: &[&str]) -> String {
    let indent = lines
        .iter()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start().len())
        .min()
        .unwrap_or(0);
    let mut cleaned: Vec<&str> = lines
        .iter()
        .map(|line| {
            let line = line.trim_end();
            if line.len() >= indent {
                &line[indent..]
            } else {
                line.trim_start()
            }
        })
        .collect();
    while cleaned.first().is_some_and(|line| line.is_empty()) {
        cleaned.remove(0);
    }
    while cleaned.last().is_some_and(|line| line.is_empty()) {
        cleaned.pop();
    }
    cleaned.join("\n")
}

/// The text of a `/** … */` block without the delimiters and the leading
/// `*` of each line.
pub fn block_doc_text(inner: &str) -> String {
    let lines: Vec<&str> = inner
        .lines()
        .map(|line| {
            let trimmed = line.trim_start();
            match trimmed.strip_prefix('*') {
                Some(rest) => rest,
                None => line,
            }
        })
        .collect();
    dedent(&lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_cover_indentation_and_whole_lines() {
        let source = Source::new("a\n    bc\r\nd", 7);
        let span = source.span(6, 8);
        assert_eq!(span.file, 7);
        assert_eq!((span.start, span.end), (2, 8));
        assert_eq!((span.start_line, span.end_line), (2, 2));
        // A span ending right after a newline does not reach the next line.
        let span = source.span(0, 2);
        assert_eq!((span.start_line, span.end_line), (1, 1));
        let span = source.span(10, 11);
        assert_eq!((span.start_line, span.end_line), (3, 3));
    }

    #[test]
    fn identifiers_escape_separators_and_count_occurrences() {
        assert_eq!(tagged("fn", "a/b#c"), "fn:a%2Fb%23c");
        assert_eq!(path_component(b"src/50%/x\xff.rs"), "src/50%25/x%FF.rs");
        let mut seen = Occurrences::default();
        assert_eq!(seen.unique("a".into()), "a");
        assert_eq!(seen.unique("b".into()), "b");
        assert_eq!(seen.unique("a".into()), "a~2");
    }

    #[test]
    fn cleans_documentation() {
        assert_eq!(dedent(&["", "  one", "    two", "  "]), "one\n  two");
        assert_eq!(
            block_doc_text("*\n * Summary.\n *\n * More.\n "),
            "Summary.\n\nMore."
        );
        assert_eq!(collapse("fn  f(\n    a: u8,\n) "), "fn f( a: u8, )");
    }
}
