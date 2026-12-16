//! Markdown helpers: converting incoming HTML to Markdown, plain-text snippets and
//! the human-friendly `.md` serialization used by the vault.

use crate::model::{Attachment, Contact, Email};

/// Convert an HTML email body into Markdown (used when importing / archiving HTML mail).
pub fn html_to_markdown(html: &str) -> String {
    let converted = html2md::parse_html(html);
    converted.trim().to_string()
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
    let mut out = String::with_capacity(input.len());
    let bytes: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == '[' {
            if let Some(close) = find_char(&bytes, i + 1, ']') {
                if close + 1 < bytes.len() && bytes[close + 1] == '(' {
                    if let Some(end) = find_char(&bytes, close + 2, ')') {
                        let label: String = bytes[i + 1..close].iter().collect();
                        out.push_str(&label);
                        i = end + 1;
                        continue;
                    }
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

fn remove_markdown_images(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '!' && i + 1 < chars.len() && chars[i + 1] == '[' {
            if let Some(close) = find_char(&chars, i + 2, ']') {
                if close + 1 < chars.len() && chars[close + 1] == '(' {
                    if let Some(end) = find_char(&chars, close + 2, ')') {
                        i = end + 1;
                        continue;
                    }
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn find_char(chars: &[char], from: usize, needle: char) -> Option<usize> {
    (from..chars.len()).find(|&i| chars[i] == needle)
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
    fn snippet_strips_markup() {
        let snip = make_snippet("# 標題\n\n> **重點**：這是一段 [連結](https://example.com) 內容。\n\n![圖](/api/media/brand)\n- 清單項目");
        assert!(snip.contains("標題"));
        assert!(snip.contains("重點"));
        assert!(snip.contains("連結"));
        assert!(!snip.contains("http"));
        assert!(!snip.contains("api/media"));
    }
}
