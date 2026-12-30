use std::{collections::HashSet, ops::Range};

use anyhow::{Context, Result, ensure};
use cssparser::{Parser, ParserInput, Token};
use roxmltree::{Document, Node, ParsingOptions};

use super::Compressed;

const SVG_NS: &str = "http://www.w3.org/2000/svg";

fn parse(source: &str) -> Result<Document<'_>> {
    // Accept the public SVG 1.1 doctype used by drawing tools, without custom entities.
    let options = ParsingOptions {
        allow_dtd: !source.contains("<!ENTITY"),
        nodes_limit: 500_000,
        ..Default::default()
    };
    let doc = Document::parse_with_options(source, options).context("无法解析 SVG 文件")?;
    let tag = doc.root_element().tag_name();
    ensure!(
        tag.name() == "svg" && tag.namespace().is_none_or(|ns| ns == SVG_NS),
        "文件的根元素必须是 SVG"
    );
    Ok(doc)
}

fn dimensions(root: Node<'_, '_>) -> (u32, u32) {
    fn length(value: &str) -> Option<f64> {
        let value = value.trim();
        let n = value
            .strip_suffix("px")
            .unwrap_or(value)
            .parse::<f64>()
            .ok()?;
        (n.is_finite() && n > 0.).then_some(n)
    }
    let mut view = root
        .attribute("viewBox")
        .unwrap_or_default()
        .split(|c: char| c.is_ascii_whitespace() || c == ',')
        .filter(|v| !v.is_empty())
        .skip(2);
    let vw = view.next().and_then(length).unwrap_or(300.);
    let vh = view.next().and_then(length).unwrap_or(150.);
    let (w, h) = match (
        root.attribute("width").and_then(length),
        root.attribute("height").and_then(length),
    ) {
        (Some(w), Some(h)) => (w, h),
        (Some(w), None) => (w, w * vh / vw),
        (None, Some(h)) => (h * vw / vh, h),
        _ => (vw, vh),
    };
    ((w.round() as u32).max(1), (h.round() as u32).max(1))
}

#[derive(Default)]
struct Names {
    ids: HashSet<String>,
    classes: HashSet<String>,
    tags: HashSet<String>,
}

#[derive(Default)]
struct References {
    ids: HashSet<String>,
    classes: HashSet<String>,
    attributes: HashSet<String>,
    structural_selectors: bool,
}

impl References {
    fn fragment(&mut self, value: &str) {
        if let Some((_, id)) = value.trim().rsplit_once('#') {
            if id.contains('%') {
                self.attributes.insert("id".into());
            } else {
                self.ids.insert(id.to_owned());
            }
        }
    }

    fn urls(&mut self, input: &mut Parser<'_, '_>, depth: usize) -> Option<()> {
        if depth > 24 {
            return None;
        }
        while let Ok(token) = input.next() {
            match token {
                Token::UnquotedUrl(url) => self.fragment(url),
                Token::Function(name) if name.eq_ignore_ascii_case("url") => {
                    let url = input
                        .parse_nested_block::<_, _, ()>(|p| Ok(p.expect_string_cloned()?))
                        .ok()?;
                    self.fragment(&url);
                }
                Token::Function(_) | Token::ParenthesisBlock => {
                    input
                        .parse_nested_block::<_, _, ()>(|p| {
                            self.urls(p, depth + 1)
                                .ok_or_else(|| p.new_custom_error(()))
                        })
                        .ok()?;
                }
                Token::CurlyBracketBlock | Token::BadUrl(_) | Token::BadString(_) => return None,
                _ => {}
            }
        }
        Some(())
    }

    fn attribute(&mut self, name: &str, value: &str) {
        match name {
            "href" => self.fragment(value),
            "begin" | "end" => {
                for event in value.split(';') {
                    let event = event.trim();
                    // Bound the number of possible prefixes for dotted SMIL syncbase IDs.
                    if event.matches('.').count() > 8 {
                        self.attributes.insert("id".into());
                        break;
                    }
                    for (dot, _) in event.match_indices('.') {
                        self.ids.insert(event[..dot].to_owned());
                    }
                }
            }
            "viewTarget"
            | "for"
            | "aria-labelledby"
            | "aria-describedby"
            | "aria-details"
            | "aria-controls"
            | "aria-flowto"
            | "aria-activedescendant"
            | "aria-owns"
            | "aria-errormessage" => self
                .ids
                .extend(value.split_ascii_whitespace().map(str::to_owned)),
            _ => {}
        }
        if value.contains('(') && (value.contains('#') || value.contains('\\')) {
            let mut input = ParserInput::new(value);
            if self.urls(&mut Parser::new(&mut input), 0).is_none() {
                self.attributes.insert("id".into());
            }
        }
    }
}

// Only discard a selector when a required tag, id or class is absent from the
// entire document. Unknown selector syntax falls back to the original stylesheet.
fn stylesheet(css: &str, names: &Names, refs: &mut References) -> Option<String> {
    let mut input = ParserInput::new(css);
    let mut p = Parser::new(&mut input);
    let mut out = String::new();
    let mut selectors = Vec::new();
    let mut start = p.position();
    let mut possible = true;
    loop {
        let end = p.position();
        let Ok(token) = p.next_including_whitespace_and_comments() else {
            break;
        };
        match token {
            Token::WhiteSpace(_) | Token::Comment(_) => {
                if start == end {
                    start = p.position();
                }
            }
            Token::IDHash(id) => {
                possible &= names.ids.contains(id.as_ref());
                refs.ids.insert(id.to_string());
            }
            Token::Delim('.') => {
                let class = p.expect_ident().ok()?;
                possible &= names.classes.contains(class.as_ref());
                refs.classes.insert(class.to_string());
            }
            Token::Ident(tag) => possible &= names.tags.contains(tag.as_ref()),
            Token::Delim('*' | '>') => {}
            Token::Delim('+' | '~') => refs.structural_selectors = true,
            Token::Colon => {
                refs.structural_selectors = true;
                p.expect_ident().ok()?;
            }
            Token::SquareBracketBlock => {
                p.parse_nested_block::<_, _, ()>(|attr| {
                    refs.attributes.insert(attr.expect_ident()?.to_string());
                    while attr.next().is_ok() {}
                    Ok(())
                })
                .ok()?;
            }
            Token::Comma | Token::CurlyBracketBlock => {
                let block = matches!(token, Token::CurlyBracketBlock);
                let selector = p.slice(start..end).trim();
                if selector.is_empty() {
                    return None;
                }
                if possible {
                    selectors.push(selector);
                }
                possible = true;
                if block {
                    let body = p
                        .parse_nested_block::<_, _, ()>(|inner| {
                            let begin = inner.position();
                            if selectors.is_empty() {
                                while inner.next().is_ok() {}
                            } else {
                                refs.urls(inner, 0)
                                    .ok_or_else(|| inner.new_custom_error(()))?;
                            }
                            Ok(inner.slice_from(begin).trim().trim_end_matches(';'))
                        })
                        .ok()?;
                    if !selectors.is_empty() && !body.is_empty() {
                        out.push_str(&selectors.join(","));
                        out.push('{');
                        out.push_str(body);
                        out.push('}');
                    }
                    selectors.clear();
                }
                start = p.position();
            }
            _ => return None,
        }
    }
    (selectors.is_empty() && p.slice_from(start).trim().is_empty()).then_some(out)
}

type Edit = (Range<usize>, String);

fn clean_styles(doc: &Document<'_>, names: &Names, refs: &mut References) -> Option<Vec<Edit>> {
    let mut edits = Vec::new();
    let mut empty = Vec::new();
    for node in doc.descendants().filter(|n| n.tag_name().name() == "style") {
        if node.children().any(|child| !child.is_text()) {
            return None;
        }
        let css = node.text().unwrap_or_default();
        if css.contains("/*!") {
            return None;
        }
        let reduced = stylesheet(css, names, refs)?;
        if reduced.is_empty() && node.attributes().all(|a| a.name() == "type") {
            empty.push((node.range(), String::new()));
        } else if let Some(text) = node.first_child() {
            // Text may span several CDATA sections and XML normalizes CRLF.
            let start = text.range().start;
            let end = start + doc.input_text()[start..node.range().end].rfind("</")?;
            let escaped = reduced
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace("]]>", "]]&gt;");
            if escaped.len() < end - start {
                edits.push((start..end, escaped));
            }
        }
    }
    if !refs.structural_selectors {
        edits.extend(empty);
    }
    Some(edits)
}

fn unused_definition(node: Node<'_, '_>, refs: &References) -> bool {
    if refs.structural_selectors
        || refs.attributes.contains("id")
        || !matches!(
            node.tag_name().name(),
            "linearGradient"
                | "radialGradient"
                | "clipPath"
                | "mask"
                | "filter"
                | "pattern"
                | "marker"
        )
        || !node
            .parent_element()
            .is_some_and(|p| p.tag_name().name() == "defs")
    {
        return false;
    }
    // A child can be targeted independently from the definition that contains it.
    !node.descendants().any(|child| {
        child
            .attribute("id")
            .is_some_and(|id| refs.ids.contains(id))
            || child.is_comment()
            || matches!(
                child.tag_name().name(),
                "style"
                    | "symbol"
                    | "view"
                    | "set"
                    | "animate"
                    | "animateMotion"
                    | "animateTransform"
            )
    })
}

fn clean_attributes(doc: &Document<'_>, refs: &References, edits: &mut Vec<Edit>) {
    for node in doc.descendants().filter(Node::is_element) {
        if node.tag_name().namespace().is_some_and(|ns| ns != SVG_NS) {
            continue;
        }
        if unused_definition(node, refs) {
            edits.push((node.range(), String::new()));
            continue;
        }
        let tag = node.tag_name().name();
        for attr in node.attributes() {
            let key = attr.name();
            if attr.namespace().is_some() || refs.attributes.contains(key) {
                continue;
            }
            let value = attr.value();
            let remove = match key {
                "id" => !matches!(tag, "symbol" | "view") && !refs.ids.contains(value),
                "name" | "data-name" => {
                    !matches!(tag, "font-face-name" | "color-profile") && !refs.ids.contains(value)
                }
                "style" => {
                    let mut input = ParserInput::new(value);
                    let mut parser = Parser::new(&mut input);
                    while parser.try_parse(|p| p.expect_semicolon()).is_ok() {}
                    parser.is_exhausted()
                }
                "class" => {
                    let used = value
                        .split_ascii_whitespace()
                        .filter(|class| refs.classes.contains(*class))
                        .collect::<Vec<_>>()
                        .join(" ");
                    if !used.is_empty()
                        && used != value
                        && doc.input_text().get(attr.range_value()) == Some(value)
                    {
                        edits.push((attr.range_value(), used));
                        continue;
                    }
                    used.is_empty()
                }
                _ => false,
            };
            if remove {
                let mut range = attr.range();
                range.start = doc.input_text()[..range.start]
                    .trim_end_matches(|c: char| c.is_ascii_whitespace())
                    .len();
                edits.push((range, String::new()));
            }
        }
    }
}

pub(super) fn rasterize(bytes: &[u8], source: super::Source) -> Result<super::jpeg_webp::Raster> {
    use resvg::{tiny_skia, usvg};
    use std::sync::OnceLock;
    let doc = parse(std::str::from_utf8(bytes)?.trim_start_matches('\u{feff}'))?;
    let mut text = false;
    for node in doc.descendants().filter(|n| n.is_element()) {
        let tag = node.tag_name().name();
        text |= tag == "text";
        ensure!(
            !matches!(
                tag,
                "image"
                    | "feImage"
                    | "foreignObject"
                    | "script"
                    | "animate"
                    | "animateMotion"
                    | "animateTransform"
                    | "set"
                    | "filter"
            ) && node.attributes().all(|a| !a.name().starts_with("on")
                && (a.name() != "href" || a.value().starts_with('#'))),
            "仅支持独立静态 SVG，暂不转换含外链、嵌入图、滤镜、动画或脚本的文件"
        );
    }
    drop(doc);
    let mut resolvers = usvg::Resolvers::default();
    // Never let an uploaded file read resources from the host filesystem.
    resolvers.image_href.resolve_string = Box::new(|_, _, _| None);
    resolvers.image_href.resolve_data = Box::new(|_, _, _, _| None);
    if text {
        static FONTS: OnceLock<usvg::FontdbResolver> = OnceLock::new();
        resolvers.font = FONTS.get_or_init(usvg::FontdbResolver::system);
    }
    let tree = usvg::Tree::from_data(bytes, &usvg::Options::default(), &resolvers)?;
    let size = tree.size().to_int_size();
    let (width, height) = (size.width(), size.height());
    source.check_dimensions(width, height)?;
    let mut pixels = tiny_skia::Pixmap::new(width, height).context("无法创建 SVG 画布")?;
    resvg::render(
        &tree,
        tiny_skia::Transform::identity(),
        &mut pixels.as_mut(),
    );
    Ok(super::jpeg_webp::Raster {
        width,
        height,
        pixels: pixels.take_demultiplied(),
        color: image::ColorType::Rgba8,
        icc: None,
        exif: None,
        xmp: None,
    })
}

pub(super) fn compress(bytes: &[u8]) -> Result<Compressed> {
    let source = std::str::from_utf8(bytes)
        .context("请选择 UTF-8 编码的 SVG 文件")?
        .trim_start_matches('\u{feff}')
        .trim_matches(|ch: char| ch.is_ascii_whitespace());
    let doc = parse(source)?;
    let (width, height) = dimensions(doc.root_element());
    let mut names = Names::default();
    let mut refs = References::default();
    let mut edits = Vec::new();
    let mut dynamic = false;
    for node in doc.descendants() {
        if node.is_comment() {
            let comment = node.text().unwrap_or_default().to_ascii_lowercase();
            if !comment.starts_with('!')
                && !comment.contains("copyright")
                && !comment.contains("license")
            {
                edits.push((node.range(), String::new()));
            }
        } else if node.is_text() {
            if matches!(
                node.parent_element().map(|n| n.tag_name().name()),
                Some("svg" | "g" | "defs" | "symbol" | "clipPath" | "mask" | "pattern")
            ) && source[node.range()]
                .bytes()
                .all(|b| b.is_ascii_whitespace())
            {
                edits.push((node.range(), String::new()));
            }
        } else if node.is_element() {
            let tag = node.tag_name().name();
            ensure!(tag != "script", "暂不支持包含脚本的 SVG");
            dynamic |= tag == "foreignObject"
                || matches!(
                    node.attribute("attributeName"),
                    Some("id" | "name" | "class" | "style" | "href" | "xlink:href")
                );
            names.tags.insert(tag.to_owned());
            if let Some(id) = node.attribute("id") {
                names.ids.insert(id.to_owned());
            }
            if let Some(classes) = node.attribute("class") {
                names
                    .classes
                    .extend(classes.split_ascii_whitespace().map(str::to_owned));
            }
            for attr in node.attributes() {
                ensure!(!attr.name().starts_with("on"), "暂不支持包含事件脚本的 SVG");
                if attr.name() == "href" {
                    let scheme = attr
                        .value()
                        .split_once(':')
                        .map(|(scheme, _)| scheme.trim());
                    ensure!(
                        !scheme.is_some_and(|s| s.eq_ignore_ascii_case("javascript")),
                        "暂不支持包含脚本链接的 SVG"
                    );
                }
                refs.attribute(attr.name(), attr.value());
            }
        } else if node.pi().is_some_and(|pi| pi.target == "xml-stylesheet") {
            dynamic = true;
        }
    }
    if !dynamic && let Some(styles) = clean_styles(&doc, &names, &mut refs) {
        edits.extend(styles);
        clean_attributes(&doc, &refs, &mut edits);
    }

    // Splice source ranges to keep path data, namespaces and mixed text intact.
    edits.sort_unstable_by_key(|(range, _)| range.start);
    let mut output = String::with_capacity(source.len());
    let mut cursor = 0;
    for (range, replacement) in edits {
        // Deleting an entire definition also covers edits to its descendants.
        if range.end <= cursor {
            continue;
        }
        ensure!(range.start >= cursor, "SVG 清理范围冲突");
        output.push_str(&source[cursor..range.start]);
        output.push_str(&replacement);
        cursor = range.end;
    }
    output.push_str(&source[cursor..]);
    drop(doc);
    parse(&output).context("SVG 压缩结果校验失败")?;
    Ok(Compressed {
        score: None,
        bytes: output.into_bytes(),
        width,
        height,
        method: "SVG 矢量优化",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn optimize(svg: &str) -> String {
        String::from_utf8(compress(svg.as_bytes()).unwrap().bytes).unwrap()
    }

    #[test]
    fn removes_unused_names_and_styles_but_preserves_paint_and_links() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 128 64">
          <!-- editor note -->
          <style>.missing, .ink { fill: url('#paint'); } #unused {stroke:red} #shape {opacity:.8}</style>
          <defs>
            <linearGradient id="paint" xlink:href="#base"/>
            <linearGradient id="base"><stop stop-color="#fff"/></linearGradient>
            <clipPath id="crop"><rect width="8" height="8"/></clipPath>
            <path id="icon" class="ink extra" name="Layer1" d="M0 0L9 9"/>
          </defs>
          <g id="shape" clip-path="url(#crop)"><use href="#icon"/></g>
          <rect id="remove" data-name="Layer2" class="extra" style=" ; "/>
        </svg>"##;
        let out = compress(svg.as_bytes()).unwrap();
        assert_eq!((out.width, out.height), (128, 64));
        let text = String::from_utf8(out.bytes).unwrap();
        for token in [
            "missing",
            "unused",
            "extra",
            "Layer",
            "editor note",
            "remove",
            "style=",
        ] {
            assert!(!text.contains(token), "{token} in {text}");
        }
        for id in ["paint", "base", "crop", "icon", "shape"] {
            assert!(text.contains(&format!("id=\"{id}\"")), "{text}");
        }
        assert!(text.contains("class=\"ink\"") && text.contains(".ink{"));
        assert_eq!(optimize(&text), text);
    }

    #[test]
    fn removes_dead_definitions_and_preserves_referenced_children() {
        let input = r##"<svg><defs>
            <linearGradient id="unused">
              <stop id="old-stop" stop-color="red"/>
            </linearGradient>
            <clipPath id="container"><path id="child" d="M1 1L4 5"/></clipPath>
            <symbol id="public-icon"><path d="M0 0H2"/></symbol>
        </defs><use href="#child"/></svg>"##;
        let output = optimize(input);
        assert!(!output.contains("linearGradient"));
        assert!(output.contains(r#"id="child""#));
        assert!(output.contains(r#"id="public-icon""#));
    }

    #[test]
    fn keeps_accessibility_animation_and_text() {
        let src = r##"<svg width="40px" height="20" aria-labelledby="heading sub">
          <title id="heading">A &amp; B</title><desc id="sub">Summary</desc>
          <style>
            <![CDATA[[name="icon"] {opacity:0.6} .ghost {fill:blue}]]>
          </style>
          <g name="icon"><animate id="intro" begin="1s"/><animate begin="intro.end+0.5s"/></g>
          <text style="fill: red"><tspan>A</tspan> <tspan>B</tspan></text>
        </svg>"##;
        let text = optimize(&src.replace('\n', "\r\n"));
        for value in [
            r#"id="heading""#,
            r#"id="sub""#,
            r#"id="intro""#,
            r#"name="icon""#,
            "A &amp; B",
            "</tspan> <tspan>",
            "fill: red",
            "opacity:0.6",
        ] {
            assert!(text.contains(value), "{text}");
        }
        assert!(!text.contains("ghost"), "{text}");
    }

    #[test]
    fn keeps_dynamic_css_and_rejects_invalid_input() {
        let animated = optimize(
            r##"<svg><path id="a"/><path id="b"/><use href="#a"><animate attributeName="href" values="#a;#b"/></use></svg>"##,
        );
        assert!(animated.contains(r#"id="b""#));
        let text = optimize(
            r#"<svg><style>@media print {#logo {fill:red}}</style><path id="logo"/></svg>"#,
        );
        assert!(text.contains(r#"id="logo""#));
        for invalid in [
            "<html/>",
            "<svg>",
            "<svg><script/></svg>",
            "<svg onload='x()'/>",
            "<!DOCTYPE svg [<!ENTITY x 'test'>]><svg>&x;</svg>",
        ] {
            assert!(compress(invalid.as_bytes()).is_err());
        }
    }
}
