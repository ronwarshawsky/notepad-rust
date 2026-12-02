//! Render Markdown without changing the document stored by the editor.
use base64::{Engine, engine::general_purpose::STANDARD};
use pulldown_cmark::{CowStr, Event, Options, Parser, Tag, html};
use std::path::Path;

/// Produce an HTML body for CommonMark and the supported GitHub-style extensions.
/// Raw HTML is displayed as text so a document cannot inject active content.
pub fn render(markdown: &str) -> String {
    render_with_base(markdown, None)
}

/// Resolve relative image paths against the saved document's directory.
/// Remote resources are not fetched by the renderer.
pub fn render_with_base(markdown: &str, base: Option<&Path>) -> String {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES;
    let events = Parser::new_ext(markdown, options).map(|event| match event {
        Event::Html(text) | Event::InlineHtml(text) => Event::Text(text),
        Event::Start(Tag::Image {
            link_type,
            dest_url,
            title,
            id,
        }) => {
            let resolved = base.and_then(|base| local_image(base, &dest_url));
            Event::Start(Tag::Image {
                link_type,
                dest_url: resolved.map(CowStr::from).unwrap_or(dest_url),
                title,
                id,
            })
        }
        other => other,
    });
    let mut output = String::new();
    html::push_html(&mut output, events);
    output
}

fn local_image(base: &Path, url: &str) -> Option<String> {
    let path_part = url.split(['?', '#']).next()?;
    let decoded = percent_encoding::percent_decode_str(path_part)
        .decode_utf8()
        .ok()?;
    if decoded.contains(':') || decoded.starts_with('/') || decoded.starts_with('\\') {
        return None;
    }
    let relative = Path::new(decoded.as_ref());
    if !relative.is_relative() {
        return None;
    }
    let mime = match relative
        .extension()?
        .to_str()?
        .to_ascii_lowercase()
        .as_str()
    {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "avif" => "image/avif",
        _ => return None,
    };
    let bytes = std::fs::read(base.join(relative)).ok()?;
    Some(format!("data:{mime};base64,{}", STANDARD.encode(bytes)))
}

#[cfg(test)]
mod tests {
    use super::{render, render_with_base};

    #[test]
    #[ntest::timeout(5000)]
    fn renders_commonmark_and_extensions_without_executing_raw_html() {
        let html = render(
            "# Привет 🦀\n\n**bold** and *italic* and ~~old~~.\n\n- [x] done\n\n| A | B |\n|---|---|\n| 1 | 2 |\n\n```rust\nlet x = 1;\n```\n\n<script>alert(1)</script>",
        );
        assert!(html.contains("<h1>Привет 🦀</h1>"));
        assert!(html.contains("<strong>bold</strong>"));
        assert!(html.contains("<em>italic</em>"));
        assert!(html.contains("<del>old</del>"));
        assert!(html.contains("type=\"checkbox\""));
        assert!(html.contains("<table>"));
        assert!(html.contains("<code class=\"language-rust\">"));
        assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
        assert!(!html.contains("<script>"));
    }

    #[test]
    #[ntest::timeout(5000)]
    fn preserves_large_document_content() {
        let source = format!("# Start\n\n{}\n\n# End", "Привет ".repeat(200_000));
        let html = render(&source);
        assert!(html.starts_with("<h1>Start</h1>"));
        assert!(html.ends_with("<h1>End</h1>\n"));
        assert_eq!(html.matches("Привет").count(), 200_000);
    }

    #[test]
    #[ntest::timeout(5000)]
    fn resolves_local_images_without_fetching_remote_urls() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("an image.png"), [0u8, 1, 2, 3]).unwrap();
        let html = render_with_base(
            "![local](an%20image.png) ![remote](https://example.com/a.png)",
            Some(dir.path()),
        );
        assert!(html.contains("src=\"data:image/png;base64,AAECAw==\""));
        assert!(html.contains("src=\"https://example.com/a.png\""));
    }
}
