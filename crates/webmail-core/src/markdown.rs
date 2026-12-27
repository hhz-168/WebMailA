//! Markdown helpers: converting incoming HTML to Markdown, plain-text snippets and
//! the human-friendly `.md` serialization used by the vault.

use crate::model::{Attachment, Contact, Email};

/// Convert an HTML email body into Markdown (used when importing / archiving HTML mail).
///
/// Marketing / newsletter HTML frequently carries `<style>` blocks and deeply nested layout
/// tables. We strip non-content blocks before conversion and collapse the huge amounts of
/// whitespace padding that `html2md` emits for wide tables, otherwise a single promo mail can
/// turn into a multi-megabyte `.md` file.
/// Poison-mail guards for html2md: nested layout tables make it blow up
/// exponentially (depth 10 already takes seconds / >1GB, depth ~2000
/// overflows the stack), so anything beyond these bounds degrades to a
/// linear plain-text extraction instead of feeding html2md.
const MAX_HTML_BYTES_FOR_MD: usize = 1_000_000;
const MAX_TABLE_NESTING: usize = 6;
const MAX_TAG_NESTING: usize = 100;
const MAX_HTML_TAGS: usize = 20_000;
const MAX_PLAIN_TEXT_CHARS: usize = 512 * 1024;

pub fn html_to_markdown(html: &str) -> String {
    let cleaned = strip_non_content_html(html);
    if cleaned.len() > MAX_HTML_BYTES_FOR_MD || html_nesting_exceeded(&cleaned) {
        return html_to_plain_text(&cleaned);
    }
    let converted = html2md::parse_html(&cleaned);
    collapse_markdown_whitespace(&converted).trim().to_string()
}

/// Linear tag scan measuring nesting depth (overall and `<table>`-only)
/// and tag count. Attribute quotes are honoured so a `>` inside an
/// attribute value cannot fake a tag boundary.
fn html_nesting_exceeded(html: &str) -> bool {
    const VOID: &[&str] = &[
        "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param",
        "source", "track", "wbr",
    ];
    let bytes = html.as_bytes();
    let mut stack: Vec<String> = Vec::new();
    let mut table_depth = 0usize;
    let mut tags = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        // Comment / doctype / processing instruction: skip to '>'.
        if html[i..].starts_with("<!--") {
            match html[i + 4..].find("-->") {
                Some(end) => i += 4 + end + 3,
                None => break,
            }
            continue;
        }
        let mut j = i + 1;
        let closing = j < bytes.len() && bytes[j] == b'/';
        if closing {
            j += 1;
        }
        let name_start = j;
        while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'-') {
            j += 1;
        }
        if j == name_start {
            i += 1; // a literal '<' in text
            continue;
        }
        let name = html[name_start..j].to_ascii_lowercase();
        // Find the tag end, respecting quoted attribute values.
        let mut quote: Option<u8> = None;
        let mut k = j;
        while k < bytes.len() {
            match quote {
                Some(q) if bytes[k] == q => quote = None,
                Some(_) => {}
                None if bytes[k] == b'"' || bytes[k] == b'\'' => quote = Some(bytes[k]),
                None if bytes[k] == b'>' => break,
                None => {}
            }
            k += 1;
        }
        if k >= bytes.len() {
            break;
        }
        let self_closing = k > i && bytes[k - 1] == b'/';
        tags += 1;
        if tags > MAX_HTML_TAGS {
            return true;
        }
        if closing {
            if let Some(pos) = stack.iter().rposition(|t| t == &name) {
                table_depth -= stack[pos..].iter().filter(|t| t.as_str() == "table").count();
                stack.truncate(pos);
            }
        } else if !self_closing && !VOID.contains(&name.as_str()) {
            if name == "table" {
                table_depth += 1;
                if table_depth > MAX_TABLE_NESTING {
                    return true;
                }
            }
            stack.push(name);
            if stack.len() > MAX_TAG_NESTING {
                return true;
            }
        }
        i = k + 1;
    }
    false
}

/// Degraded conversion for poison/oversized HTML: strip tags linearly,
/// keep block breaks, decode the common entities, cap the output.
fn html_to_plain_text(html: &str) -> String {
    const BLOCK: &[&str] = &[
        "p", "div", "tr", "li", "h1", "h2", "h3", "h4", "h5", "h6", "blockquote", "table",
        "ul", "ol", "pre", "section", "article", "header", "footer",
    ];
    let bytes = html.as_bytes();
    let mut out = String::new();
    let mut chars = 0usize;
    let mut i = 0usize;
    while i < bytes.len() && chars < MAX_PLAIN_TEXT_CHARS {
        if bytes[i] == b'<' {
            if html[i..].starts_with("<!--") {
                match html[i + 4..].find("-->") {
                    Some(end) => {
                        i += 4 + end + 3;
                        continue;
                    }
                    None => break,
                }
            }
            let mut j = i + 1;
            if j < bytes.len() && bytes[j] == b'/' {
                j += 1;
            }
            let name_start = j;
            while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'-') {
                j += 1;
            }
            let name = html[name_start..j].to_ascii_lowercase();
            let mut quote: Option<u8> = None;
            let mut k = j;
            while k < bytes.len() {
                match quote {
                    Some(q) if bytes[k] == q => quote = None,
                    Some(_) => {}
                    None if bytes[k] == b'"' || bytes[k] == b'\'' => quote = Some(bytes[k]),
                    None if bytes[k] == b'>' => break,
                    None => {}
                }
                k += 1;
            }
            if k >= bytes.len() {
                break;
            }
            if name == "br" || BLOCK.contains(&name.as_str()) {
                out.push('\n');
                chars += 1;
            } else if matches!(name.as_str(), "td" | "th") {
                out.push(' ');
                chars += 1;
            }
            i = k + 1;
            continue;
        }
        if bytes[i] == b'&' {
            let window_end = (i + 13).min(html.len());
            if let Some(semi) = html[i..window_end].find(';') {
                let entity = &html[i + 1..i + semi];
                let decoded = match entity {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" | "#39" => Some('\''),
                    "nbsp" => Some(' '),
                    _ => entity
                        .strip_prefix("#x")
                        .or_else(|| entity.strip_prefix("#X"))
                        .and_then(|h| u32::from_str_radix(h, 16).ok())
                        .or_else(|| entity.strip_prefix('#').and_then(|d| d.parse().ok()))
                        .and_then(char::from_u32),
                };
                if let Some(ch) = decoded {
                    out.push(ch);
                    chars += 1;
                    i += semi + 1;
                    continue;
                }
            }
        }
        let ch_len = html[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
        out.push_str(&html[i..i + ch_len]);
        chars += 1;
        i += ch_len;
    }
    // Collapse blank-line runs left by stripped layout markup.
    let mut lines: Vec<&str> = Vec::new();
    for line in out.lines() {
        let line = line.trim();
        if line.is_empty() && lines.last().map(|l: &&str| l.is_empty()).unwrap_or(true) {
            continue;
        }
        lines.push(line);
    }
    lines.join("\n").trim().to_string()
}

/// Remove blocks that never carry readable mail content: comments, `<head>`, `<style>`,
/// `<script>` and `<title>`.
fn strip_non_content_html(html: &str) -> String {
    let mut out = strip_tag_blocks(html, "head");
    out = strip_tag_blocks(&out, "style");
    out = strip_tag_blocks(&out, "script");
    out = strip_tag_blocks(&out, "title");
    strip_html_comments(&out)
}

fn strip_tag_blocks(html: &str, tag: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let open_prefix = format!("<{tag}");
    let close_tag = format!("</{tag}");
    let mut out = String::with_capacity(html.len());
    let mut cursor = 0usize;
    while let Some(rel) = lower[cursor..].find(&open_prefix) {
        let start = cursor + rel;
        // Make sure the tag name ends here (e.g. `<style` vs `<strong`).
        let after = lower.as_bytes().get(start + open_prefix.len()).copied().unwrap_or(b'>');
        if !(after == b'>' || after == b' ' || after == b'\t' || after == b'\n' || after == b'\r' || after == b'/') {
            out.push_str(&html[cursor..start + open_prefix.len()]);
            cursor = start + open_prefix.len();
            continue;
        }
        let Some(open_end_rel) = lower[start..].find('>') else {
            break;
        };
        let body_start = start + open_end_rel + 1;
        out.push_str(&html[cursor..start]);
        // Self-closing or already closed inside the opening tag: just drop the tag.
        if html.as_bytes().get(start + open_end_rel.wrapping_sub(1)) == Some(&b'/') {
            cursor = body_start;
            continue;
        }
        match lower[body_start..].find(&close_tag) {
            Some(close_rel) => {
                let close_start = body_start + close_rel;
                match lower[close_start..].find('>') {
                    Some(end_rel) => cursor = close_start + end_rel + 1,
                    None => return out,
                }
            }
            None => return out,
        }
    }
    out.push_str(&html[cursor..]);
    out
}

fn strip_html_comments(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        match rest[start..].find("-->") {
            Some(end) => rest = &rest[start + end + 3..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

/// Collapse runs of spaces/tabs to a single space (outside fenced code blocks) and drop
/// table rows that only consist of pipes and dashes padding.
fn collapse_markdown_whitespace(markdown: &str) -> String {
    let mut out = String::with_capacity(markdown.len().min(512 * 1024));
    let mut in_code = false;
    let mut prev_is_sep = false;
    for line in markdown.lines() {
        let trimmed = line.trim_end();
        if trimmed.trim_start().starts_with("```") {
            in_code = !in_code;
            out.push_str(trimmed);
            out.push('\n');
            continue;
        }
        if in_code {
            out.push_str(line);
            out.push('\n');
            continue;
        }
        let mut collapsed = String::with_capacity(trimmed.len().min(4096));
        let mut prev_space = false;
        let mut dash_run = 0usize;
        for ch in trimmed.chars() {
            if ch == ' ' || ch == '\t' {
                prev_space = true;
                dash_run = 0;
                continue;
            }
            if ch == '-' {
                dash_run += 1;
                // Wide layout tables emit separator cells with thousands of dashes; keep
                // Markdown table separators valid with just three.
                if dash_run <= 3 {
                    collapsed.push('-');
                }
                prev_space = false;
                continue;
            }
            if prev_space && !collapsed.is_empty() {
                collapsed.push(' ');
            }
            prev_space = false;
            dash_run = 0;
            collapsed.push(ch);
        }
        let compact = collapsed.trim();
        // Skip empty table cells/separator rows left behind by huge layout tables.
        if compact.is_empty() {
            out.push('\n');
            prev_is_sep = false;
            continue;
        }
        if compact.starts_with('|') && compact.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ')) {
            // Collapse duplicate separator rows into a single one.
            // (Track the previous line kind instead of rescanning `out`
            // per row, which is quadratic on layout-table mail.)
            if !prev_is_sep {
                out.push_str(compact);
                out.push('\n');
            }
            prev_is_sep = true;
            continue;
        }
        prev_is_sep = false;
        out.push_str(compact);
        out.push('\n');
    }
    // Trim trailing blank lines but keep paragraph separation.
    while out.ends_with("\n\n\n") {
        out.pop();
    }
    out
}

/// Strip common Markdown syntax into a single-line plain-text snippet.
pub fn make_snippet(markdown: &str) -> String {
    let mut out = String::new();
    let mut in_code = false;
    for line in markdown.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if in_code || trimmed.is_empty() {
            continue;
        }
        // Skip pure image lines / horizontal rules.
        if trimmed.starts_with("![") || trimmed.chars().all(|c| c == '-' || c == '*' || c == '_') {
            continue;
        }
        let mut text = trimmed.to_string();
        // Links: [label](url) -> label
        text = replace_markdown_links(&text);
        // Remove images that appear inline.
        text = remove_markdown_images(&text);
        // Headings, quotes, list markers and tables.
        let text = text.trim_start_matches('#').trim_start_matches('>').trim();
        let text = text
            .trim_start_matches("- ")
            .trim_start_matches("* ")
            .trim_start_matches("+ ")
            .trim();
        let text = strip_emphasis(text);
        let text = text.replace('|', " ");
        let cleaned = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if cleaned.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&cleaned);
        if out.chars().count() >= 180 {
            break;
        }
    }
    let mut chars: Vec<char> = out.chars().collect();
    if chars.len() > 150 {
        chars.truncate(150);
        let mut s: String = chars.into_iter().collect();
        s = s.trim_end().to_string();
        s.push('…');
        s
    } else {
        chars.into_iter().collect()
    }
}

fn replace_markdown_links(input: &str) -> String {
    if !input.contains("](") {
        return input.to_string();
    }
    // Monotonic scan pointers keep this linear even on attacker bodies
    // full of unmatched '[' (a naive find-per-bracket is quadratic).
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    let mut close = 0usize;
    let mut paren = 0usize;
    while i < chars.len() {
        if chars[i] == '[' {
            if close < i + 1 {
                close = i + 1;
            }
            while close < chars.len() && chars[close] != ']' {
                close += 1;
            }
            if close < chars.len() && close + 1 < chars.len() && chars[close + 1] == '(' {
                if paren < close + 2 {
                    paren = close + 2;
                }
                while paren < chars.len() && chars[paren] != ')' {
                    paren += 1;
                }
                if paren < chars.len() {
                    out.extend(&chars[i + 1..close]);
                    i = paren + 1;
                    continue;
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn remove_markdown_images(input: &str) -> String {
    if !input.contains("![") {
        return input.to_string();
    }
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let mut close = 0usize;
    let mut paren = 0usize;
    while i < chars.len() {
        if chars[i] == '!' && i + 1 < chars.len() && chars[i + 1] == '[' {
            if close < i + 2 {
                close = i + 2;
            }
            while close < chars.len() && chars[close] != ']' {
                close += 1;
            }
            if close < chars.len() && close + 1 < chars.len() && chars[close + 1] == '(' {
                if paren < close + 2 {
                    paren = close + 2;
                }
                while paren < chars.len() && chars[paren] != ')' {
                    paren += 1;
                }
                if paren < chars.len() {
                    i = paren + 1;
                    continue;
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn strip_emphasis(input: &str) -> String {
    input
        .replace("**", "")
        .replace("__", "")
        .replace("~~", "")
        .replace('`', "")
        .replace('*', "")
        .replace('_', " ")
}

fn yaml_string(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_string())
}

fn yaml_contacts(list: &[Contact]) -> String {
    let items: Vec<String> = list.iter().map(|c| yaml_string(&c.formatted())).collect();
    format!("[{}]", items.join(", "))
}

fn yaml_labels(labels: &[String]) -> String {
    let items: Vec<String> = labels.iter().map(|l| yaml_string(l)).collect();
    format!("[{}]", items.join(", "))
}

/// Serialize an email as a Markdown file with YAML front matter.
pub fn render_email_markdown(email: &Email) -> String {
    let mut out = String::new();
    out.push_str("---\n");
    out.push_str(&format!("id: {}\n", yaml_string(&email.id)));
    out.push_str(&format!("thread_id: {}\n", yaml_string(&email.thread_id)));
    out.push_str(&format!("folder: {}\n", yaml_string(&email.folder)));
    out.push_str(&format!("from: {}\n", yaml_string(&email.from.formatted())));
    out.push_str(&format!("to: {}\n", yaml_contacts(&email.to)));
    out.push_str(&format!("cc: {}\n", yaml_contacts(&email.cc)));
    out.push_str(&format!("bcc: {}\n", yaml_contacts(&email.bcc)));
    out.push_str(&format!("subject: {}\n", yaml_string(&email.subject)));
    out.push_str(&format!("date: {}\n", yaml_string(&email.date.to_rfc3339())));
    if email.date_suspect {
        out.push_str("date_suspect: true\n");
    }
    out.push_str(&format!("read: {}\n", email.read));
    out.push_str(&format!("starred: {}\n", email.starred));
    out.push_str(&format!("important: {}\n", email.important));
    out.push_str(&format!("labels: {}\n", yaml_labels(&email.labels)));
    out.push_str(&format!("category: {}\n", yaml_string(&email.category)));
    match &email.cover {
        Some(cover) => out.push_str(&format!("cover: {}\n", yaml_string(cover))),
        None => out.push_str("cover: null\n"),
    }
    if let Some(message_id) = &email.message_id {
        out.push_str(&format!("message_id: {}\n", yaml_string(message_id)));
    }
    if let Some(imap_uid) = email.imap_uid {
        out.push_str(&format!("imap_uid: {imap_uid}\n"));
    }
    if let Some(uid_validity) = email.uid_validity {
        out.push_str(&format!("uid_validity: {uid_validity}\n"));
    }
    if let Some(account_key) = &email.account_key {
        out.push_str(&format!("account_key: {}\n", yaml_string(account_key)));
    }
    if let Some(imap_folder) = &email.imap_folder {
        out.push_str(&format!("imap_folder: {}\n", yaml_string(imap_folder)));
    }
    if !email.imap_locations.is_empty() {
        if let Ok(json) = serde_json::to_string(&email.imap_locations) {
            out.push_str(&format!("imap_locations: {json}\n"));
        }
    }
    if email.remote_deleted {
        out.push_str("remote_deleted: true\n");
    }
    if let Some(raw_sha256) = &email.raw_sha256 {
        out.push_str(&format!("raw_sha256: {}\n", yaml_string(raw_sha256)));
    }
    if let Some(raw_size) = email.raw_size {
        out.push_str(&format!("raw_size: {raw_size}\n"));
    }
    if let Some(calendar) = &email.calendar {
        if let Ok(json) = serde_json::to_string(calendar) {
            out.push_str(&format!("calendar: {json}\n"));
        }
    }
    if let Some(auth) = &email.auth {
        if let Ok(json) = serde_json::to_string(auth) {
            out.push_str(&format!("auth: {json}\n"));
        }
    }
    out.push_str(&format!("snippet: {}\n", yaml_string(&email.snippet)));
    out.push_str("attachments:\n");
    if email.attachments.is_empty() {
        out.push_str("  []\n");
    } else {
        for att in &email.attachments {
            out.push_str(&attachment_yaml(att));
        }
    }
    out.push_str("---\n\n");
    out.push_str(email.body_md.trim_end());
    out.push('\n');
    out
}

fn attachment_yaml(att: &Attachment) -> String {
    format!(
        "  - id: {}\n    name: {}\n    mime: {}\n    size: {}\n    kind: {}\n    office: {}\n",
        yaml_string(&att.id),
        yaml_string(&att.name),
        yaml_string(&att.mime),
        att.size,
        yaml_string(&att.kind),
        att.office
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_html_to_markdown() {
        let md = html_to_markdown("<h1>Hello</h1><p>World <strong>wide</strong> <a href=\"https://example.com\">web</a></p>");
        assert!(md.contains("Hello"));
        assert!(md.contains("wide"));
        assert!(md.contains("https://example.com"));
    }

    #[test]
    fn nested_table_poison_mail_degrades_fast() {
        for depth in [20usize, 2000] {
            let mut html = String::new();
            for _ in 0..depth {
                html.push_str("<table><tr><td>");
            }
            html.push_str("深處內容 &amp; 文字");
            for _ in 0..depth {
                html.push_str("</td></tr></table>");
            }
            let start = std::time::Instant::now();
            let md = html_to_markdown(&html);
            assert!(start.elapsed() < std::time::Duration::from_secs(2), "depth {depth}");
            assert!(md.contains("深處內容 & 文字"), "depth {depth}: {md}");
        }
        // Oversized flat HTML also degrades instead of feeding html2md.
        let big = "<p>段落</p>".repeat(200_000);
        assert!(html_to_markdown(&big).contains("段落"));
    }

    #[test]
    fn normal_table_mail_still_converts_to_markdown_table() {
        let html = "<table><tr><th>項目</th><th>金額</th></tr><tr><td>午餐</td><td>120</td></tr></table><p>謝謝</p>";
        let md = html_to_markdown(html);
        assert!(md.contains("項目") && md.contains("午餐") && md.contains("謝謝"), "{md}");
        assert!(md.contains('|'), "table structure lost: {md}");
    }

    #[test]
    fn snippet_strips_markup() {
        let snip = make_snippet("# 標題\n\n> **重點**：這是一段 [連結](https://example.com) 內容。\n\n![圖](/api/media/brand)\n- 清單項目");
        assert!(snip.contains("標題"));
        assert!(snip.contains("重點"));
        assert!(snip.contains("連結"));
        assert!(!snip.contains("http"));
        assert!(!snip.contains("api/media"));
    }

    #[test]
    fn snippet_handles_bracket_flood() {
        let body = "[".repeat(200_000) + "](https://example.com)";
        let snip = make_snippet(&body);
        assert!(snip.chars().count() <= 151);
    }

}
