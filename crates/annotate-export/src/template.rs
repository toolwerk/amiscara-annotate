//! The template language of the export (`docs/export.md`, section „Vorlagen“): a small part
//! of a well known logic-less template syntax.
//!
//! - `{{name}}` writes a value. A list of tags is written as `a, b`, the annotations as
//!   their number, a flag as `true` or nothing.
//! - `{{#name}}…{{/name}}` writes its content once per entry of a list (tags, annotations),
//!   once for a text that is not empty or a flag that is set, else not at all.
//! - `{{^name}}…{{/name}}` writes its content only where `{{#name}}` would not.
//! - `{{! … }}` is a comment, `{{.}}` the current tag in `{{#tags}}`, `{{tag}}` the same
//!   as the note vault takes a tag (white space inside as `-`).
//!
//! A line that holds nothing but one section or comment tag and white space disappears with
//! its line break, so sections do not leave empty lines. A tag ends on its own line. Names
//! are looked up in the entry of the innermost section first, then outwards. Nothing is
//! escaped, the output is Markdown; only inside the front matter (from a first line `---` to
//! the next line `---`) values are escaped for a YAML string in double quotes. A name that is
//! not in [`NAMES`] is an error, so that a typing mistake shows instead of writing nothing.

use std::borrow::Cow;
use std::fmt;

use crate::{ExportAnnotation, ExportDocument};

/// Largest template in bytes.
pub const MAX_TEMPLATE_BYTES: usize = 64 * 1024;

/// Every name a template may use.
pub const NAMES: &[&str] = &[
    "title",
    "authors",
    "file",
    "link",
    "date",
    "tags",
    "hashtags",
    "annotations",
    "quote",
    "note",
    "page",
    "color",
    "color_meaning",
    "author",
    "generator",
    "orphaned",
    "tag",
    ".",
];

/// What is wrong with a template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TemplateErrorKind {
    /// A name that is not in [`NAMES`].
    UnknownName(String),
    /// A section that is not closed, or closed by the tag of another one.
    Unclosed(String),
    /// A closing tag without its opening tag.
    UnexpectedClose(String),
    /// `{{` without `}}` on the same line.
    Unterminated,
    /// Larger than [`MAX_TEMPLATE_BYTES`].
    TooLarge,
}

/// An error in a template and the line it is on, from 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateError {
    pub line: u32,
    pub kind: TemplateErrorKind,
}

impl fmt::Display for TemplateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let line = self.line;
        match &self.kind {
            TemplateErrorKind::UnknownName(name) => {
                write!(f, "line {line}: unknown name {{{{{name}}}}}")
            }
            TemplateErrorKind::Unclosed(name) => {
                write!(f, "line {line}: section {name} not closed")
            }
            TemplateErrorKind::UnexpectedClose(name) => {
                write!(f, "line {line}: {{{{/{name}}}}} without its section")
            }
            TemplateErrorKind::Unterminated => write!(f, "line {line}: {{{{ without }}}}"),
            TemplateErrorKind::TooLarge => {
                write!(f, "template larger than {MAX_TEMPLATE_BYTES} bytes")
            }
        }
    }
}

impl std::error::Error for TemplateError {}

/// A checked template, ready to write documents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Template {
    nodes: Vec<Node>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Node {
    Text(String),
    Var {
        name: Name,
        /// Inside the front matter: escaped for a YAML string.
        front: bool,
    },
    Section {
        name: Name,
        inverted: bool,
        children: Vec<Node>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Name {
    Title,
    Authors,
    File,
    Link,
    Date,
    Tags,
    Hashtags,
    Annotations,
    Quote,
    Note,
    Page,
    Color,
    ColorMeaning,
    Author,
    Generator,
    Orphaned,
    Tag,
    Dot,
}

impl Name {
    fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "title" => Self::Title,
            "authors" => Self::Authors,
            "file" => Self::File,
            "link" => Self::Link,
            "date" => Self::Date,
            "tags" => Self::Tags,
            "hashtags" => Self::Hashtags,
            "annotations" => Self::Annotations,
            "quote" => Self::Quote,
            "note" => Self::Note,
            "page" => Self::Page,
            "color" => Self::Color,
            "color_meaning" => Self::ColorMeaning,
            "author" => Self::Author,
            "generator" => Self::Generator,
            "orphaned" => Self::Orphaned,
            "tag" => Self::Tag,
            "." => Self::Dot,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sigil {
    Var,
    Open,
    Inverted,
    Close,
    Comment,
}

#[derive(Debug)]
enum Token {
    Text(String),
    Tag {
        sigil: Sigil,
        name: String,
        line: u32,
        front: bool,
    },
}

/// The kind and name of the tag between `{{` and `}}`.
fn tag(inner: &str) -> (Sigil, String) {
    let (sigil, rest) = match inner.trim_start().chars().next() {
        Some('#') => (Sigil::Open, &inner.trim_start()[1..]),
        Some('^') => (Sigil::Inverted, &inner.trim_start()[1..]),
        Some('/') => (Sigil::Close, &inner.trim_start()[1..]),
        Some('!') => (Sigil::Comment, ""),
        _ => (Sigil::Var, inner),
    };
    (sigil, rest.trim().to_owned())
}

/// A line that is one section or comment tag with white space around it.
fn standalone(line: &str) -> Option<(Sigil, String)> {
    let trimmed = line.trim();
    let inner = trimmed.strip_prefix("{{")?.strip_suffix("}}")?;
    if inner.contains("{{") || inner.contains("}}") {
        return None;
    }
    let (sigil, name) = tag(inner);
    (sigil != Sigil::Var).then_some((sigil, name))
}

fn tokenize(text: &str) -> Result<Vec<Token>, TemplateError> {
    let mut tokens = Vec::new();
    // 0: before the front matter, 1: inside, 2: after or none.
    let mut front_state = 0u8;
    for (index, line) in text.split_inclusive('\n').enumerate() {
        let number = u32::try_from(index + 1).unwrap_or(u32::MAX);
        let bare = line.trim_end_matches(['\n', '\r']);
        let front = match front_state {
            0 if index == 0 && bare == "---" => {
                front_state = 1;
                false
            }
            0 => {
                front_state = 2;
                false
            }
            1 if bare == "---" => {
                front_state = 2;
                false
            }
            1 => true,
            _ => false,
        };
        if let Some((sigil, name)) = standalone(line) {
            tokens.push(Token::Tag {
                sigil,
                name,
                line: number,
                front,
            });
            continue;
        }
        let mut rest = line;
        while let Some(start) = rest.find("{{") {
            if start > 0 {
                tokens.push(Token::Text(rest[..start].to_owned()));
            }
            let after = &rest[start + 2..];
            let Some(end) = after.find("}}") else {
                return Err(TemplateError {
                    line: number,
                    kind: TemplateErrorKind::Unterminated,
                });
            };
            let (sigil, name) = tag(&after[..end]);
            tokens.push(Token::Tag {
                sigil,
                name,
                line: number,
                front,
            });
            rest = &after[end + 2..];
        }
        if !rest.is_empty() {
            tokens.push(Token::Text(rest.to_owned()));
        }
    }
    Ok(tokens)
}

/// An open section while parsing.
struct Frame {
    name: Name,
    raw: String,
    inverted: bool,
    line: u32,
    children: Vec<Node>,
}

fn known(raw: &str, line: u32) -> Result<Name, TemplateError> {
    Name::parse(raw).ok_or_else(|| TemplateError {
        line,
        kind: TemplateErrorKind::UnknownName(raw.to_owned()),
    })
}

impl Template {
    /// Checks `text` and turns it into a template.
    ///
    /// # Errors
    ///
    /// The first error in reading order, with its line.
    pub fn parse(text: &str) -> Result<Self, TemplateError> {
        if text.len() > MAX_TEMPLATE_BYTES {
            return Err(TemplateError {
                line: 1,
                kind: TemplateErrorKind::TooLarge,
            });
        }
        let mut root = Vec::new();
        let mut stack: Vec<Frame> = Vec::new();
        for token in tokenize(text)? {
            let (sigil, raw, line, front) = match token {
                Token::Text(text) => {
                    let children = stack
                        .last_mut()
                        .map_or(&mut root, |frame| &mut frame.children);
                    children.push(Node::Text(text));
                    continue;
                }
                Token::Tag {
                    sigil,
                    name,
                    line,
                    front,
                } => (sigil, name, line, front),
            };
            match sigil {
                Sigil::Comment => {}
                Sigil::Var => {
                    let name = known(&raw, line)?;
                    let children = stack
                        .last_mut()
                        .map_or(&mut root, |frame| &mut frame.children);
                    children.push(Node::Var { name, front });
                }
                Sigil::Open | Sigil::Inverted => stack.push(Frame {
                    name: known(&raw, line)?,
                    raw,
                    inverted: sigil == Sigil::Inverted,
                    line,
                    children: Vec::new(),
                }),
                Sigil::Close => {
                    let Some(frame) = stack.pop() else {
                        return Err(TemplateError {
                            line,
                            kind: TemplateErrorKind::UnexpectedClose(raw),
                        });
                    };
                    if Name::parse(&raw) != Some(frame.name) {
                        return Err(TemplateError {
                            line,
                            kind: TemplateErrorKind::Unclosed(frame.raw),
                        });
                    }
                    let node = Node::Section {
                        name: frame.name,
                        inverted: frame.inverted,
                        children: frame.children,
                    };
                    let children = stack
                        .last_mut()
                        .map_or(&mut root, |frame| &mut frame.children);
                    children.push(node);
                }
            }
        }
        if let Some(frame) = stack.pop() {
            return Err(TemplateError {
                line: frame.line,
                kind: TemplateErrorKind::Unclosed(frame.raw),
            });
        }
        Ok(Self { nodes: root })
    }

    /// Writes `document` through the template.
    #[must_use]
    pub fn render(&self, document: &ExportDocument) -> String {
        let tags = document_tags(document);
        let mut scopes = vec![Scope::Document(document, &tags)];
        let mut out = String::new();
        render(&self.nodes, &mut scopes, &mut out);
        out
    }
}

/// The tags of all annotations, in the order they first occur.
fn document_tags(document: &ExportDocument) -> Vec<String> {
    let mut tags: Vec<String> = Vec::new();
    for tag in document.annotations.iter().flat_map(|a| &a.tags) {
        if !tags.contains(tag) {
            tags.push(tag.clone());
        }
    }
    tags
}

enum Scope<'a> {
    Document(&'a ExportDocument, &'a [String]),
    Annotation(&'a ExportAnnotation),
    Item(&'a str),
}

enum Value<'a> {
    Text(Cow<'a, str>),
    Flag(bool),
    Strings(&'a [String]),
    Annotations(&'a [ExportAnnotation]),
}

impl Value<'_> {
    fn truthy(&self) -> bool {
        match self {
            Self::Text(text) => !text.is_empty(),
            Self::Flag(flag) => *flag,
            Self::Strings(items) => !items.is_empty(),
            Self::Annotations(items) => !items.is_empty(),
        }
    }
}

/// Tags as `#tag`, white space inside a tag as `-`.
fn hashtags(tags: &[String]) -> String {
    tags.iter()
        .map(|tag| format!("#{}", vault_tag(tag)))
        .collect::<Vec<_>>()
        .join(" ")
}

/// `text` on one line: a line break (also `\r\n`) and every other control character but the
/// tab become a space. For the values that are one line by nature, so that a title or
/// name from a PDF or another device cannot start a Markdown block of its own.
fn one_line(text: &str) -> Cow<'_, str> {
    let control = |c: char| c.is_control() && c != '\t';
    if text.contains(control) {
        Cow::Owned(
            text.replace("\r\n", " ")
                .chars()
                .map(|c| if control(c) { ' ' } else { c })
                .collect(),
        )
    } else {
        Cow::Borrowed(text)
    }
}

/// `text` for a YAML string in double quotes: on one line, `\` and `"` escaped.
fn yaml(text: &str) -> String {
    one_line(text).replace('\\', "\\\\").replace('"', "\\\"")
}

/// A tag as the note vault takes it: white space inside as `-`.
fn vault_tag(tag: &str) -> String {
    one_line(tag)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("-")
}

fn text(value: &str) -> Option<Value<'_>> {
    Some(Value::Text(Cow::Borrowed(value)))
}

fn lookup<'a>(scope: &Scope<'a>, name: Name) -> Option<Value<'a>> {
    match *scope {
        Scope::Document(document, tags) => match name {
            Name::Title => Some(Value::Text(one_line(&document.title))),
            Name::Authors => Some(Value::Text(one_line(&document.authors))),
            Name::File => Some(Value::Text(one_line(&document.file))),
            Name::Link => text(&document.link),
            Name::Date => text(&document.date),
            Name::Tags => Some(Value::Strings(tags)),
            Name::Hashtags => Some(Value::Text(Cow::Owned(hashtags(tags)))),
            Name::Annotations => Some(Value::Annotations(&document.annotations)),
            _ => None,
        },
        Scope::Annotation(annotation) => match name {
            Name::Quote => Some(Value::Text(one_line(&annotation.quote))),
            Name::Note => text(&annotation.note),
            Name::Page => Some(Value::Text(Cow::Owned(
                annotation
                    .page
                    .map(|page| page.to_string())
                    .unwrap_or_default(),
            ))),
            Name::Color => text(&annotation.color),
            Name::ColorMeaning => Some(Value::Text(one_line(&annotation.color_meaning))),
            Name::Tags => Some(Value::Strings(&annotation.tags)),
            Name::Hashtags => Some(Value::Text(Cow::Owned(hashtags(&annotation.tags)))),
            Name::Author => Some(Value::Text(one_line(&annotation.author))),
            Name::Date => text(&annotation.date),
            Name::Link => text(&annotation.link),
            Name::Generator => Some(Value::Text(one_line(&annotation.generator))),
            Name::Orphaned => Some(Value::Flag(annotation.orphaned)),
            _ => None,
        },
        Scope::Item(item) => match name {
            Name::Dot => Some(Value::Text(one_line(item))),
            Name::Tag => Some(Value::Text(Cow::Owned(vault_tag(item)))),
            _ => None,
        },
    }
}

fn resolve<'a>(scopes: &[Scope<'a>], name: Name) -> Option<Value<'a>> {
    scopes.iter().rev().find_map(|scope| lookup(scope, name))
}

fn render<'a>(nodes: &[Node], scopes: &mut Vec<Scope<'a>>, out: &mut String) {
    for node in nodes {
        match node {
            Node::Text(text) => out.push_str(text),
            Node::Var { name, front } => {
                let value = match resolve(scopes, *name) {
                    Some(Value::Text(text)) => text.into_owned(),
                    Some(Value::Flag(true)) => "true".to_owned(),
                    Some(Value::Flag(false)) | None => String::new(),
                    Some(Value::Strings(items)) => items
                        .iter()
                        .map(|item| one_line(item))
                        .collect::<Vec<_>>()
                        .join(", "),
                    Some(Value::Annotations(items)) => items.len().to_string(),
                };
                if *front {
                    out.push_str(&yaml(&value));
                } else {
                    out.push_str(&value);
                }
            }
            Node::Section {
                name,
                inverted,
                children,
            } => {
                let value = resolve(scopes, *name);
                let truthy = value.as_ref().is_some_and(Value::truthy);
                if *inverted {
                    if !truthy {
                        render(children, scopes, out);
                    }
                    continue;
                }
                match value {
                    Some(Value::Strings(items)) => {
                        for item in items {
                            scopes.push(Scope::Item(item));
                            render(children, scopes, out);
                            scopes.pop();
                        }
                    }
                    Some(Value::Annotations(items)) => {
                        for item in items {
                            scopes.push(Scope::Annotation(item));
                            render(children, scopes, out);
                            scopes.pop();
                        }
                    }
                    _ if truthy => render(children, scopes, out),
                    _ => {}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn annotation(quote: &str, note: &str, tags: &[&str]) -> ExportAnnotation {
        ExportAnnotation {
            quote: quote.into(),
            note: note.into(),
            page: Some(3),
            tags: tags.iter().map(|t| (*t).to_owned()).collect(),
            ..ExportAnnotation::default()
        }
    }

    fn document() -> ExportDocument {
        ExportDocument {
            title: "Titel".into(),
            authors: String::new(),
            file: "a.pdf".into(),
            link: "L".into(),
            date: "2026-12-07".into(),
            annotations: vec![
                annotation("eins", "", &["x", "y z"]),
                annotation("zwei\nZeilen", "Notiz", &["x"]),
            ],
            quotes_withheld: false,
        }
    }

    fn render(text: &str) -> String {
        Template::parse(text).expect("template").render(&document())
    }

    fn error(text: &str) -> TemplateError {
        Template::parse(text).expect_err("error")
    }

    #[test]
    fn variables_write_values() {
        assert_eq!(render("{{title}} {{ file }}"), "Titel a.pdf");
        assert_eq!(
            render("{{tags}} | {{hashtags}} | {{annotations}}"),
            "x, y z | #x #y-z | 2"
        );
        assert_eq!(
            render("[{{quote}}]"),
            "[]",
            "no quote outside an annotation"
        );
    }

    #[test]
    fn sections_repeat_lists_and_test_texts() {
        assert_eq!(
            render("{{#annotations}}<{{quote}}|{{title}}>{{/annotations}}"),
            "<eins|Titel><zwei Zeilen|Titel>"
        );
        assert_eq!(render("{{#tags}}[{{.}}]{{/tags}}"), "[x][y z]");
        assert_eq!(
            render("{{#authors}}A{{/authors}}{{^authors}}none{{/authors}}"),
            "none"
        );
        assert_eq!(render("{{#title}}T{{/title}}"), "T");
        assert_eq!(
            render("{{#annotations}}{{#note}}n{{/note}}{{^note}}-{{/note}}{{/annotations}}"),
            "-n"
        );
    }

    #[test]
    fn flags_write_true_or_nothing() {
        let mut doc = document();
        doc.annotations[1].orphaned = true;
        let template = Template::parse(
            "{{#annotations}}{{orphaned}}{{#orphaned}}!{{/orphaned}};{{/annotations}}",
        )
        .expect("template");
        assert_eq!(template.render(&doc), ";true!;");
    }

    #[test]
    fn standalone_tag_lines_disappear() {
        let text = "a\n  {{#annotations}}\n- {{quote}}\n  {{/annotations}}\n{{! comment }}\nb\n";
        assert_eq!(render(text), "a\n- eins\n- zwei Zeilen\nb\n");
        assert_eq!(render("x {{#title}}\ny{{/title}}"), "x \ny");
    }

    #[test]
    fn front_matter_values_are_escaped() {
        let mut doc = document();
        doc.title = "Er sagte \"ja\" \\ dann\nweiter".into();
        let template =
            Template::parse("---\ntitle: \"{{title}}\"\n---\n# {{title}}\n").expect("template");
        assert_eq!(
            template.render(&doc),
            "---\ntitle: \"Er sagte \\\"ja\\\" \\\\ dann weiter\"\n---\n# Er sagte \"ja\" \\ dann weiter\n"
        );
        let later = Template::parse("x\n---\n{{title}}\n---\n").expect("template");
        assert_eq!(
            later.render(&doc),
            "x\n---\nEr sagte \"ja\" \\ dann weiter\n---\n"
        );
    }

    #[test]
    fn values_of_one_line_stay_on_one_line() {
        let mut doc = document();
        doc.title = "Skript\u{c}Kap. 3\n\n![](https://example.org/p.png)".into();
        doc.authors = "A\r\nB\u{1b}".into();
        doc.annotations[0].author = "Lena\n# Kopf".into();
        doc.annotations[0].color_meaning = "Wich\ttig\n".into();
        doc.annotations[0].generator = "KI\u{7f}".into();
        doc.annotations[0].note = "Zeile 1\nZeile 2".into();
        let template = Template::parse(
            "{{title}}|{{authors}}{{#annotations}}|{{author}}|{{color_meaning}}|{{generator}}|{{note}}{{/annotations}}",
        )
        .expect("template");
        assert_eq!(
            template.render(&doc),
            "Skript Kap. 3  ![](https://example.org/p.png)|A B |Lena # Kopf|Wich\ttig |KI |Zeile 1\nZeile 2\
             ||||Notiz"
        );
        let front = Template::parse("---\ntitle: \"{{title}}\"\n---\n").expect("template");
        assert!(!front.render(&doc).contains('\u{c}'));
    }

    #[test]
    fn tags_stay_on_one_line_without_control_characters() {
        let mut doc = document();
        doc.annotations[0].tags = vec!["x\n\n# Kopf".into(), "a\u{1b}[31m".into()];
        let template =
            Template::parse("{{tags}}|{{hashtags}}|{{#tags}}{{tag}};{{/tags}}").expect("template");
        assert_eq!(
            template.render(&doc),
            "x  # Kopf, a [31m, x|#x-#-Kopf #a-[31m #x|x-#-Kopf;a-[31m;x;"
        );
    }

    #[test]
    fn tags_can_be_written_as_the_vault_takes_them() {
        assert_eq!(
            render("{{#tags}}[{{.}}|{{tag}}]{{/tags}}"),
            "[x|x][y z|y-z]"
        );
        assert_eq!(render("{{tag}}"), "", "no tag outside a tag");
    }

    #[test]
    fn errors_name_their_line() {
        assert_eq!(
            error("a\n{{titel}}"),
            TemplateError {
                line: 2,
                kind: TemplateErrorKind::UnknownName("titel".into())
            }
        );
        assert_eq!(
            error("{{#annotations}}\n\n{{quote}}"),
            TemplateError {
                line: 1,
                kind: TemplateErrorKind::Unclosed("annotations".into())
            }
        );
        assert_eq!(
            error("{{#tags}}{{/annotations}}"),
            TemplateError {
                line: 1,
                kind: TemplateErrorKind::Unclosed("tags".into())
            }
        );
        assert_eq!(
            error("x\n\n{{/note}}"),
            TemplateError {
                line: 3,
                kind: TemplateErrorKind::UnexpectedClose("note".into())
            }
        );
        assert_eq!(
            error("ok\n{{title\n}}"),
            TemplateError {
                line: 2,
                kind: TemplateErrorKind::Unterminated
            }
        );
        assert_eq!(
            error("{{}}").kind,
            TemplateErrorKind::UnknownName(String::new())
        );
        assert_eq!(
            error(&"x".repeat(MAX_TEMPLATE_BYTES + 1)).kind,
            TemplateErrorKind::TooLarge
        );
        assert_eq!(render("a{{! titel }}b"), "ab", "a comment names nothing");
    }

    #[test]
    fn every_name_is_known_and_every_known_name_is_listed() {
        let mut seen = Vec::new();
        for name in NAMES {
            let parsed = Name::parse(name).unwrap_or_else(|| panic!("{name} not known"));
            assert!(!seen.contains(&parsed), "{name} twice");
            seen.push(parsed);
        }
        let all = [
            Name::Title,
            Name::Authors,
            Name::File,
            Name::Link,
            Name::Date,
            Name::Tags,
            Name::Hashtags,
            Name::Annotations,
            Name::Quote,
            Name::Note,
            Name::Page,
            Name::Color,
            Name::ColorMeaning,
            Name::Author,
            Name::Generator,
            Name::Orphaned,
            Name::Tag,
            Name::Dot,
        ];
        for name in all {
            // A match without a wildcard: a new variant does not compile until it is here.
            match name {
                Name::Title
                | Name::Authors
                | Name::File
                | Name::Link
                | Name::Date
                | Name::Tags
                | Name::Hashtags
                | Name::Annotations
                | Name::Quote
                | Name::Note
                | Name::Page
                | Name::Color
                | Name::ColorMeaning
                | Name::Author
                | Name::Generator
                | Name::Orphaned
                | Name::Tag
                | Name::Dot => assert!(seen.contains(&name), "{name:?} missing in NAMES"),
            }
        }
    }

    #[test]
    fn the_standard_template_is_valid() {
        assert!(Template::parse(crate::STANDARD_TEMPLATE).is_ok());
    }
}
