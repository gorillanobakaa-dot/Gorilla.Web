//! HTML to blocks. Each text node is emitted once; code keeps its whitespace.

use scraper::{ElementRef, Html, Node, Selector};
use serde::{Deserialize, Serialize};
use url::Url;

pub mod pdf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Heading,
    Text,
    Code,
    Table,
    List,
    Quote,
    Link,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Block {
    pub kind: Kind,
    /// Markdown for headings, lists, tables and quotes; the exact source text for code.
    pub text: String,
    /// Language hint of a code block.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub lang: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FormField {
    pub name: String,
    /// `text`, `search`, `password`, `hidden`, `textarea`, `select`, `checkbox`, `radio`, `submit`, etc.
    pub kind: String,
    #[serde(default)]
    pub value: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Form {
    /// 1-based index on the page.
    pub id: usize,
    pub action: String,
    /// `"GET"` or `"POST"`.
    pub method: String,
    pub fields: Vec<FormField>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageInfo {
    /// 1-based index on the page.
    pub id: usize,
    pub src: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub alt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Extracted {
    pub title: String,
    pub blocks: Vec<Block>,
    pub links: Vec<Block>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forms: Vec<Form>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<ImageInfo>,
    /// Subtrees dropped as furniture or hidden content.
    pub removed: usize,
    /// True when only the page's main region was read.
    pub main_only: bool,
}

/// With `number_links`, each link is followed by `[n]` in the text and `links` holds the
/// address of each number, as lynx does.
pub fn extract(html: &str, base: &Url, number_links: bool) -> Extracted {
    read(html, base, number_links, false)
}

/// Where a link's text starts, in `extract_marked`; its end is the `[n]` that follows.
pub const LINK_START: char = '\0';

/// As `extract` with numbered links, and `LINK_START` before the text of each, for a view that
/// shows the text itself as the link.
pub fn extract_marked(html: &str, base: &Url) -> Extracted {
    read(html, base, true, true)
}

fn read(html: &str, base: &Url, number_links: bool, mark_links: bool) -> Extracted {
    let document = Html::parse_document(html);
    let select = |css: &str| {
        let selector = Selector::parse(css).expect("static selector");
        document.select(&selector).collect::<Vec<_>>()
    };
    let base = select("base[href]")
        .first()
        .and_then(|e| e.value().attr("href"))
        .and_then(|h| base.join(h).ok())
        .unwrap_or_else(|| base.clone());
    let title = select("title").first().map(|e| squeeze(&e.text().collect::<String>())).unwrap_or_default();

    // The main region, when the page names one and it holds real text.
    let main = ["main", "[role=main]", "article"].iter().find_map(|css| {
        let found = select(css);
        match found.as_slice() {
            [one] if text_len(*one) > 200 => Some(*one),
            _ => None,
        }
    });
    let root = main.or_else(|| select("body").first().copied()).unwrap_or_else(|| document.root_element());

    let mut walker = Walker { base, number_links, mark_links, out: Extracted { title, main_only: main.is_some(), ..Default::default() }, inline: String::new() };
    walker.children(root);
    walker.flush();
    walker.out
}

/// Plain text (and JSON, markdown) as one block per blank-line separated paragraph.
pub fn plain(text: &str, code: bool) -> Extracted {
    let text = text.replace("\r\n", "\n").replace(LINK_START, "");
    let blocks = text
        .split("\n\n")
        .map(|p| p.trim_matches('\n'))
        .filter(|p| !p.trim().is_empty())
        .map(|p| Block { kind: if code { Kind::Code } else { Kind::Text }, text: p.to_string(), lang: String::new() })
        .collect();
    Extracted { blocks, ..Default::default() }
}

pub fn squeeze(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn text_len(element: ElementRef) -> usize {
    element.text().map(|t| t.trim().len()).sum()
}

fn link_density(element: ElementRef) -> f32 {
    let total = text_len(element);
    if total == 0 {
        return 1.0;
    }
    let selector = Selector::parse("a").expect("static selector");
    element.select(&selector).map(text_len).sum::<usize>() as f32 / total as f32
}

const NEVER: &[&str] = &[
    "script", "style", "noscript", "template", "svg", "canvas", "iframe", "object", "embed",
    "button", "input", "select", "textarea", "dialog", "head", "audio", "video",
];

fn is_furniture(element: ElementRef) -> bool {
    let value = element.value();
    let name = value.name();
    if NEVER.contains(&name) || value.attr("hidden").is_some() || value.attr("aria-hidden") == Some("true") {
        return true;
    }
    let style: String = value.attr("style").unwrap_or("").chars().filter(|c| !c.is_whitespace()).collect();
    if style.contains("display:none") || style.contains("visibility:hidden") {
        return true;
    }
    let role = value.attr("role").unwrap_or("");
    if name == "nav" || role == "navigation" || role == "search" {
        return true;
    }
    // Asides, headers and footers can hold warnings and version notes, so they go only
    // when they are mostly links.
    let chrome = matches!(name, "aside" | "footer" | "header") || matches!(role, "banner" | "contentinfo" | "complementary");
    chrome && link_density(element) > 0.5
}

struct Walker {
    base: Url,
    number_links: bool,
    mark_links: bool,
    out: Extracted,
    inline: String,
}

impl Walker {
    fn push(&mut self, kind: Kind, text: String, lang: String) {
        if !text.trim().is_empty() {
            self.out.blocks.push(Block { kind, text, lang });
        }
    }

    fn flush(&mut self) {
        let text = tidy(&std::mem::take(&mut self.inline));
        self.push(Kind::Text, text, String::new());
    }

    fn children(&mut self, element: ElementRef) {
        for child in element.children() {
            match child.value() {
                Node::Text(text) => self.inline.push_str(&collapse(text)),
                Node::Element(_) => {
                    if let Some(child) = ElementRef::wrap(child) {
                        self.element(child);
                    }
                }
                _ => {}
            }
        }
    }

    fn element(&mut self, element: ElementRef) {
        if is_furniture(element) {
            self.out.removed += 1;
            return;
        }
        match element.value().name() {
            name @ ("h1" | "h2" | "h3" | "h4" | "h5" | "h6") => {
                self.flush();
                let level = usize::from(name.as_bytes()[1] - b'0');
                let text = self.inline_text(element);
                // Documentation sites hang a pilcrow or section anchor on every heading.
                let text = text.trim_end_matches(['\u{b6}', '\u{a7}', '#', ' ']);
                if !text.is_empty() {
                    self.push(Kind::Heading, format!("{} {text}", "#".repeat(level)), String::new());
                }
            }
            "pre" => {
                self.flush();
                let mut code = String::new();
                code_text(element, &mut code);
                let code = code.trim_matches(['\n', '\r']).trim_end().to_string();
                self.push(Kind::Code, code, language(element));
            }
            "ul" | "ol" => {
                self.flush();
                let mut lines = Vec::new();
                self.list(element, 0, &mut lines);
                self.push(Kind::List, lines.join("\n"), String::new());
            }
            "table" => self.table(element),
            "blockquote" => {
                self.flush();
                let text = self.inline_text(element);
                if !text.is_empty() {
                    self.push(Kind::Quote, format!("> {text}"), String::new());
                }
            }
            "br" => self.inline.push('\n'),
            "form" => {
                self.collect_form(element);
                self.flush();
                self.children(element);
                self.flush();
            }
            "p" | "div" | "section" | "article" | "main" | "header" | "footer" | "aside" | "figure"
            | "figcaption" | "details" | "summary" | "dl" | "dt" | "dd" | "fieldset" | "hr" | "address" => {
                self.flush();
                self.children(element);
                self.flush();
            }
            _ => {
                let mut piece = String::new();
                self.inline_element(element, &mut piece);
                // A custom element may wrap whole blocks.
                if has_blocks(element) {
                    self.children(element);
                } else {
                    self.inline.push_str(&piece);
                }
            }
        }
    }

    fn inline_text(&mut self, element: ElementRef) -> String {
        let mut text = String::new();
        self.inline_children(element, &mut text);
        squeeze(&text)
    }

    fn inline_children(&mut self, element: ElementRef, out: &mut String) {
        for child in element.children() {
            match child.value() {
                Node::Text(text) => out.push_str(&collapse(text)),
                Node::Element(_) => {
                    if let Some(child) = ElementRef::wrap(child) {
                        if !is_furniture(child) {
                            self.inline_element(child, out);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn inline_element(&mut self, element: ElementRef, out: &mut String) {
        let value = element.value();
        match value.name() {
            "br" => out.push(' '),
            "img" => {
                self.collect_image(element);
                if let Some(alt) = value.attr("alt").map(squeeze).filter(|a| !a.is_empty()) {
                    out.push_str(&format!("[image: {alt}]"));
                }
            }
            "code" | "kbd" | "samp" => {
                let code = squeeze(&element.text().collect::<String>());
                if !code.is_empty() {
                    out.push_str(&format!("`{code}`"));
                }
            }
            "a" => {
                let start = out.len();
                self.inline_children(element, out);
                let labeled = !out[start..].trim().is_empty();
                let number = if labeled { self.link(value.attr("href")) } else { None };
                if let (true, Some(number)) = (self.number_links, number) {
                    let end = out.trim_end().len();
                    out.insert_str(end, &format!("[{number}]"));
                    if self.mark_links {
                        let first = start + (out[start..].len() - out[start..].trim_start().len());
                        out.insert(first, LINK_START);
                    }
                }
            }
            "p" | "div" | "li" | "dt" | "dd" => {
                out.push(' ');
                self.inline_children(element, out);
                out.push(' ');
            }
            _ => self.inline_children(element, out),
        }
    }

    /// The link's number, counted from 1; one number per address.
    fn link(&mut self, href: Option<&str>) -> Option<usize> {
        let target = href.filter(|h| !h.starts_with('#')).and_then(|h| self.base.join(h).ok())?;
        if !matches!(target.scheme(), "http" | "https") {
            return None;
        }
        let suffix = format!("] {target}");
        if let Some(at) = self.out.links.iter().position(|l| l.text.ends_with(&suffix)) {
            return Some(at + 1);
        }
        let number = self.out.links.len() + 1;
        self.out.links.push(Block { kind: Kind::Link, text: format!("[{number}{suffix}"), lang: String::new() });
        Some(number)
    }

    fn collect_image(&mut self, img: ElementRef) {
        if self.out.images.len() >= 24 {
            return;
        }
        let val = img.value();
        let src_raw = val.attr("src").or_else(|| val.attr("data-src")).map(str::trim).unwrap_or("");
        if src_raw.is_empty() {
            return;
        }
        let Ok(url) = self.base.join(src_raw) else {
            return;
        };
        if !matches!(url.scheme(), "http" | "https") {
            return;
        }
        let width = val.attr("width").and_then(|s| s.trim().trim_end_matches("px").parse::<u32>().ok());
        let height = val.attr("height").and_then(|s| s.trim().trim_end_matches("px").parse::<u32>().ok());
        if width.is_some_and(|w| w <= 2) || height.is_some_and(|h| h <= 2) {
            return;
        }
        let src = url.to_string();
        if self.out.images.iter().any(|existing| existing.src == src) {
            return;
        }
        let alt = val.attr("alt").map(squeeze).unwrap_or_default();
        let id = self.out.images.len() + 1;
        self.out.images.push(ImageInfo { id, src, alt, width, height });
    }

    fn collect_form(&mut self, form: ElementRef) {
        if self.out.forms.len() >= 20 {
            return;
        }
        let val = form.value();
        let action_raw = val.attr("action").map(str::trim).unwrap_or("");
        let action_url = if action_raw.is_empty() {
            Some(self.base.clone())
        } else {
            self.base.join(action_raw).ok()
        };
        let Some(action_url) = action_url.filter(|u| matches!(u.scheme(), "http" | "https")) else {
            return;
        };
        let method = match val.attr("method").map(|m| m.trim().to_ascii_uppercase()).as_deref() {
            Some("POST") => "POST".to_string(),
            _ => "GET".to_string(),
        };
        let selector = Selector::parse("input, textarea, select, button").expect("static selector");
        let opt_sel = Selector::parse("option").expect("static selector");
        let mut fields = Vec::new();
        for el in form.select(&selector) {
            if fields.len() >= 50 {
                break;
            }
            let v = el.value();
            if v.attr("disabled").is_some() {
                continue;
            }
            let tag = v.name();
            let name = v.attr("name").map(str::trim).unwrap_or("").to_string();
            if name.is_empty() {
                continue;
            }
            let label = v
                .attr("placeholder")
                .or_else(|| v.attr("aria-label"))
                .map(squeeze)
                .unwrap_or_default();
            match tag {
                "input" => {
                    let kind = v.attr("type").map(|t| t.trim().to_ascii_lowercase()).filter(|t| !t.is_empty()).unwrap_or_else(|| "text".into());
                    if matches!(kind.as_str(), "button" | "reset" | "file" | "image") {
                        continue;
                    }
                    let value = if matches!(kind.as_str(), "checkbox" | "radio") {
                        if v.attr("checked").is_some() {
                            v.attr("value").unwrap_or("on").to_string()
                        } else {
                            String::new()
                        }
                    } else {
                        v.attr("value").unwrap_or("").to_string()
                    };
                    fields.push(FormField { name, kind, value, label, options: Vec::new() });
                }
                "textarea" => {
                    let value = el.text().collect::<String>();
                    fields.push(FormField { name, kind: "textarea".into(), value, label, options: Vec::new() });
                }
                "select" => {
                    let mut options = Vec::new();
                    let mut selected = String::new();
                    for opt in el.select(&opt_sel) {
                        let ov = opt.value().attr("value").map(str::to_string).unwrap_or_else(|| squeeze(&opt.text().collect::<String>()));
                        if opt.value().attr("selected").is_some() || selected.is_empty() {
                            selected = ov.clone();
                        }
                        if !options.contains(&ov) {
                            options.push(ov);
                        }
                    }
                    fields.push(FormField { name, kind: "select".into(), value: selected, label, options });
                }
                "button" => {
                    let btype = v.attr("type").map(|t| t.trim().to_ascii_lowercase()).unwrap_or_else(|| "submit".into());
                    if btype == "submit" {
                        let value = v.attr("value").unwrap_or("").to_string();
                        fields.push(FormField { name, kind: "submit".into(), value, label, options: Vec::new() });
                    }
                }
                _ => {}
            }
        }
        if !fields.is_empty() {
            let id = self.out.forms.len() + 1;
            self.out.forms.push(Form { id, action: action_url.to_string(), method, fields });
        }
    }

    fn list(&mut self, list: ElementRef, depth: usize, lines: &mut Vec<String>) {
        let ordered = list.value().name() == "ol";
        let mut number = 0;
        for item in list.children().filter_map(ElementRef::wrap) {
            if is_furniture(item) {
                self.out.removed += 1;
                continue;
            }
            number += 1;
            let marker = if ordered { format!("{number}.") } else { "-".to_string() };
            let mut text = String::new();
            let mut nested = Vec::new();
            let mut codes = Vec::new();
            for child in item.children() {
                match child.value() {
                    Node::Text(t) => text.push_str(&collapse(t)),
                    Node::Element(_) => {
                        let Some(child) = ElementRef::wrap(child) else { continue };
                        if is_furniture(child) {
                            self.out.removed += 1;
                        } else if matches!(child.value().name(), "ul" | "ol") {
                            nested.push(child);
                        } else if child.value().name() == "pre" {
                            codes.push(child);
                        } else {
                            self.inline_element(child, &mut text);
                        }
                    }
                    _ => {}
                }
            }
            let text = squeeze(&text);
            let indent = "  ".repeat(depth);
            if !text.is_empty() {
                lines.push(format!("{indent}{marker} {text}"));
            }
            for pre in codes {
                let mut code = String::new();
                code_text(pre, &mut code);
                lines.push(format!("{indent}```\n{}\n{indent}```", code.trim_matches('\n').trim_end()));
            }
            for inner in nested {
                self.list(inner, depth + 1, lines);
            }
        }
    }

    fn table(&mut self, table: ElementRef) {
        let rows = Selector::parse("tr").expect("static selector");
        let nested = Selector::parse("table, pre").expect("static selector");
        // A table that holds tables or code is page layout, not data.
        if table.select(&nested).next().is_some() {
            self.flush();
            self.children(table);
            self.flush();
            return;
        }
        self.flush();
        let mut lines = Vec::new();
        for row in table.select(&rows) {
            if is_furniture(row) {
                continue;
            }
            let cells: Vec<String> = row
                .children()
                .filter_map(ElementRef::wrap)
                .filter(|c| matches!(c.value().name(), "td" | "th") && !is_furniture(*c))
                .map(|c| self.inline_text(c).replace('|', "\\|"))
                .collect();
            if cells.iter().any(|c| !c.is_empty()) {
                lines.push(format!("| {} |", cells.join(" | ")));
            }
        }
        self.push(Kind::Table, lines.join("\n"), String::new());
    }
}

fn has_blocks(element: ElementRef) -> bool {
    let selector = Selector::parse("p, div, pre, ul, ol, table, h1, h2, h3, h4, h5, h6").expect("static selector");
    element.select(&selector).next().is_some()
}

/// Whitespace runs become one space, keeping a leading and a trailing one.
fn collapse(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut space = false;
    for c in text.chars() {
        if c.is_whitespace() && c != '\u{a0}' {
            space = true;
            continue;
        }
        if space {
            out.push(' ');
            space = false;
        }
        out.push(c);
    }
    if space {
        out.push(' ');
    }
    out
}

fn tidy(text: &str) -> String {
    text.split('\n').map(squeeze).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n")
}

/// Text of a `pre` exactly as written. Line numbers and copy buttons are left out.
fn code_text(element: ElementRef, out: &mut String) {
    for child in element.children() {
        match child.value() {
            Node::Text(text) => out.push_str(text),
            Node::Element(value) => {
                let gutter = value.classes().any(|c| matches!(c, "line-number" | "line-numbers" | "linenos" | "lineno" | "gutter"));
                if value.name() == "br" {
                    out.push('\n');
                } else if let Some(child) = ElementRef::wrap(child) {
                    if !gutter && !matches!(value.name(), "button" | "script" | "style" | "svg") {
                        // Some highlighters wrap each line in a block element with no newline.
                        if matches!(value.name(), "div" | "li") && !out.is_empty() && !out.ends_with('\n') {
                            out.push('\n');
                        }
                        code_text(child, out);
                    }
                }
            }
            _ => {}
        }
    }
}

/// From `language-x`, `lang-x`, `highlight-x` or rustdoc's `rust` class on the `pre`, its
/// `code` child or its two nearest ancestors.
fn language(pre: ElementRef) -> String {
    let inside = pre.children().filter_map(ElementRef::wrap).filter(|e| e.value().name() == "code");
    let around = pre.ancestors().take(2).filter_map(ElementRef::wrap);
    for element in std::iter::once(pre).chain(inside).chain(around) {
        for class in element.value().classes() {
            for prefix in ["language-", "lang-", "highlight-source-", "highlight-"] {
                if let Some(lang) = class.strip_prefix(prefix) {
                    if !matches!(lang, "" | "default" | "none") {
                        return lang.to_string();
                    }
                }
            }
            if class == "rust" {
                return "rust".to_string();
            }
        }
        if let Some(lang) = element.value().attr("data-lang") {
            return lang.to_string();
        }
    }
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(html: &str) -> Extracted {
        extract(html, &Url::parse("https://example.com/docs/page").unwrap(), false)
    }

    #[test]
    fn documentation_fixture() {
        let page = run(include_str!("../../../fixtures/docs.html"));
        let all = page.blocks.iter().map(|b| b.text.as_str()).collect::<Vec<_>>().join("\n");
        assert!(page.main_only);
        assert_eq!(page.title, "Install - Example Docs");
        let code = page.blocks.iter().find(|b| b.kind == Kind::Code).unwrap();
        assert_eq!(code.text, "fn main() {\n    if true {\n        println!(\"a < b\");\n    }\n}");
        assert_eq!(code.lang, "rust");
        assert!(all.contains("## Install"));
        assert!(all.contains("Do **not**") || all.contains("Do not run this as root"));
        assert!(all.contains("| Option | Default |\n| --jobs | 4 |"));
        assert!(all.contains("- First step\n  - Nested step"));
        assert!(all.contains("Use `cargo build` and read the guide."));
        for gone in ["tracker", "color: red", "Home", "Products", "Hidden text"] {
            assert!(!all.contains(gone), "{gone}");
        }
        assert_eq!(page.links[0].text, "[1] https://example.com/docs/guide");
        let base = Url::parse("https://example.com/").unwrap();
        let numbered = extract("<p><a href=/a>one</a>, <a href=/b>two</a>, <a href=/a>one</a></p>", &base, true);
        assert_eq!(numbered.blocks[0].text, "one[1], two[2], one[1]");
    }

    #[test]
    fn a_page_cannot_forge_a_link_mark() {
        let base = Url::parse("https://example.com/").unwrap();
        let page = extract_marked("<p>a\0b &#0; <a href=/x> here </a> c[1]</p><pre>\0d</pre>", &base);
        let all: String = page.blocks.iter().map(|b| b.text.as_str()).collect();
        assert_eq!(all.matches(LINK_START).count(), 1, "{all:?}");
        assert!(all.contains("\0here[1]"), "{all:?}");
    }

    #[test]
    fn each_text_node_once() {
        let page = run("<body><div><div><p>alpha <b>beta</b></p></div>tail</div></body>");
        let texts: Vec<_> = page.blocks.iter().map(|b| b.text.as_str()).collect();
        assert_eq!(texts, ["alpha beta", "tail"]);
    }

    #[test]
    fn forms_and_fields_are_extracted() {
        let html = r#"<body>
            <form action="/search" method="get">
                <input type="search" name="q" placeholder="Search docs">
                <input type="hidden" name="lang" value="en">
            </form>
            <form action="https://example.com/login" method="POST">
                <input type="text" name="user" value="alice">
                <input type="password" name="pass">
                <select name="role"><option value="reader">Reader</option><option value="editor" selected>Editor</option></select>
            </form>
        </body>"#;
        let page = run(html);
        assert_eq!(page.forms.len(), 2);
        assert_eq!(page.forms[0].method, "GET");
        assert_eq!(page.forms[0].action, "https://example.com/search");
        assert_eq!(page.forms[0].fields.len(), 2);
        assert_eq!(page.forms[0].fields[0].name, "q");
        assert_eq!(page.forms[0].fields[0].label, "Search docs");
        assert_eq!(page.forms[1].method, "POST");
        assert_eq!(page.forms[1].fields[2].kind, "select");
        assert_eq!(page.forms[1].fields[2].value, "editor");
        assert_eq!(page.forms[1].fields[2].options, ["reader", "editor"]);
    }

    #[test]
    fn extracts_images_skips_trackers_and_non_http() {
        let html = r#"<body>
            <img src="/img/logo.png" alt="Site logo" width="200" height="80">
            <img src="/img/logo.png" alt="Duplicate">
            <img src="https://cdn.example.com/pixel.gif" width="1" height="1" alt="tracker">
            <img src="data:image/png;base64,AAAA" alt="inline">
            <img src="https://cdn.example.com/photo.jpg" alt="Mountain view">
        </body>"#;
        let page = run(html);
        assert_eq!(page.images.len(), 2);
        assert_eq!(page.images[0].id, 1);
        assert_eq!(page.images[0].src, "https://example.com/img/logo.png");
        assert_eq!(page.images[0].alt, "Site logo");
        assert_eq!(page.images[0].width, Some(200));
        assert_eq!(page.images[0].height, Some(80));
        assert_eq!(page.images[1].id, 2);
        assert_eq!(page.images[1].src, "https://cdn.example.com/photo.jpg");
        assert_eq!(page.images[1].alt, "Mountain view");
    }
}

#[cfg(test)]
mod speed {
    use super::*;

    /// Speed of HTML extraction; see `speed_pack` in web-budget for what the ceiling means.
    #[test]
    fn speed_extract() {
        let body: String = (0..5000).map(|i| format!("<h2>Part {i}</h2><p>Words and a <a href=\"/p{i}\">link</a> in part {i}.</p>")).collect();
        let html = format!("<html><title>big</title><body><main>{body}</main></body></html>");
        let base = url::Url::parse("https://example.com/").unwrap();
        let started = std::time::Instant::now();
        let found = extract(&html, &base, true);
        let took = started.elapsed();
        println!("speed_extract: {} bytes, {} blocks, in {took:?}", html.len(), found.blocks.len());
        assert!(!found.blocks.is_empty());
        assert!(took.as_secs() < 30, "{took:?}");
    }
}
