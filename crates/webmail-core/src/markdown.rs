//! Markdown helpers: converting incoming HTML to Markdown, plain-text snippets and
//! the human-friendly `.md` serialization used by the vault.

use crate::model::{Attachment, Contact, Email};

/// Convert an HTML email body into Markdown (used when importing / archiving HTML mail).
///
/// This is a purpose-built *linear* converter, not html2md: html2md
/// blows up exponentially on the branching nested layout tables that
/// bank / marketing mail is built from (depth 6 already takes
/// seconds, real mail wedged sync), which forced a guard
/// (table depth > 4 or > 40 tables) that degraded exactly those
/// messages to flat plain text — data tables flattened into loose
/// lines and every image dropped. The converter below parses into
/// an arena DOM in one pass and renders each node once:
/// - data tables (rows x columns of short cells, no nested table)
///   become GFM Markdown tables wherever they sit inside layout
///   tables;
/// - layout tables flatten in document order, preserving the
///   image/text sequence;
/// - images become Markdown images: `cid:` sources stay `cid:`
///   here and are rewritten to the local attachment URL at import
///   time (see store), remote images keep their URL and the reader
///   blocks them behind the existing opt-in placeholder.
/// Poison-mail bounds stay, but they are now linear-work bounds
/// (input bytes / node count / render depth), so ordinary bank
/// mail (tens of KB, ~10 deep, dozens of tables) converts fully
/// and only truly extreme payloads degrade to plain text.
const MAX_HTML_BYTES_FOR_MD: usize = 2_000_000;
const MAX_HTML_NODES: usize = 100_000;
const MAX_RENDER_DEPTH: usize = 48;
const MAX_PLAIN_TEXT_CHARS: usize = 512 * 1024;
const MAX_MD_CHARS: usize = 512 * 1024;

thread_local! {
    /// `<base href>` of the message being converted, for resolving
    /// relative link/image URLs. Set/restored by html_to_markdown;
    /// conversion is synchronous and never re-enters itself.
    static BASE_HREF: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

fn find_base_href(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let mut from = 0usize;
    while let Some(rel) = lower[from..].find("<base") {
        let start = from + rel;
        let end = lower[start..].find('>').map(|e| start + e)?;
        let attrs = parse_attrs(&html[start + 5..end]);
        if let Some((_, href)) = attrs.iter().find(|(n, _)| n == "href") {
            let href = href.trim();
            let l = href.to_ascii_lowercase();
            if l.starts_with("https://") || l.starts_with("http://") {
                return Some(href.to_string());
            }
        }
        from = end + 1;
    }
    None
}

/// `<meta http-equiv="refresh" content="0;url=...">` is the whole
/// message in some bank mail; surface the target as a link instead
/// of blanking the mail (never auto-follow it).
fn find_meta_refresh(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let mut from = 0usize;
    while let Some(rel) = lower[from..].find("<meta") {
        let start = from + rel;
        let Some(end_rel) = lower[start..].find('>') else { break };
        let end = start + end_rel;
        let attrs = parse_attrs(&html[start + 5..end]);
        let get = |n: &str| attrs.iter().find(|(k, _)| k == n).map(|(_, v)| v.as_str());
        if get("http-equiv").is_some_and(|v| v.trim().eq_ignore_ascii_case("refresh")) {
            if let Some(content) = get("content") {
                if let Some(pos) = content.to_ascii_lowercase().find("url=") {
                    let url = content[pos + 4..].trim().trim_matches(|c| c == '"' || c == '\'').trim();
                    if let Some(url) = md_url(url) {
                        return Some(url);
                    }
                }
            }
        }
        from = end + 1;
    }
    None
}

pub fn html_to_markdown(html: &str) -> String {
    let previous_base = BASE_HREF.with(|b| b.borrow_mut().replace(find_base_href(html).unwrap_or_default()));
    let md = html_to_markdown_inner(html);
    // Meta refresh target (head is stripped during conversion);
    // resolve while <base> is still in scope.
    let refresh = find_meta_refresh(html);
    BASE_HREF.with(|b| *b.borrow_mut() = previous_base);
    if let Some(url) = refresh {
        if !md.contains(&url) {
            let link = format!("[轉址連結]({url})");
            return if md.trim().is_empty() { link } else { format!("{md}\n\n{link}") };
        }
    }
    md
}

fn html_to_markdown_inner(html: &str) -> String {
    let cleaned = strip_non_content_html(html);
    if cleaned.len() > MAX_HTML_BYTES_FOR_MD {
        return html_to_plain_text(&cleaned);
    }
    let nodes = parse_html_dom(&cleaned);
    if nodes.len() > MAX_HTML_NODES {
        return html_to_plain_text(&cleaned);
    }
    let md = render_block_children(&nodes, 0, 0);
    let md = cleanup_markdown(&md);
    if md.trim().is_empty() {
        return html_to_plain_text(&cleaned);
    }
    md.chars().take(MAX_MD_CHARS).collect::<String>().trim().to_string()
}

// ---------------------------------------------------------------------------
// Arena DOM
// ---------------------------------------------------------------------------

#[derive(Default)]
struct HtmlNode {
    name: String,
    attrs: Vec<(String, String)>,
    children: Vec<usize>,
    text: String,
}

impl HtmlNode {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }
    /// Fully hidden (display/visibility/opacity/clip/preheader
    /// class): the whole subtree is invisible in a browser.
    fn is_hidden(&self) -> bool {
        if self.attr("hidden").is_some() {
            return true;
        }
        if let Some(class) = self.attr("class") {
            if class
                .split_whitespace()
                .any(|t| matches!(t.to_ascii_lowercase().as_str(), "preheader" | "hidden" | "d-none" | "hide"))
            {
                return true;
            }
        }
        let Some(style) = self.attr("style") else { return false };
        let mut zero_box = false;
        let mut overflow_hidden = false;
        for decl in style.split(';') {
            let Some((key, value)) = decl.split_once(':') else { continue };
            let key = key.trim().to_ascii_lowercase();
            let value = value.trim().trim_end_matches("!important").trim().to_ascii_lowercase();
            let zero = is_zero_css_value(&value);
            match key.as_str() {
                "display" if value == "none" => return true,
                "visibility" if value == "hidden" || value == "collapse" => return true,
                "mso-hide" if value == "all" => return true,
                "content-visibility" if value == "hidden" => return true,
                "opacity" if zero => return true,
                "clip" if value.starts_with("rect(") && value[5..].trim_end_matches(')').split(|c| c == ',' || c == ' ').filter(|t| !t.is_empty()).all(is_zero_css_value) => return true,
                "clip-path" if value.starts_with("inset(") => {
                    let inner = value[6..].trim_end_matches(')');
                    if inner.split_whitespace().next().is_some_and(|t| t.trim_end_matches('%').parse::<f64>().map(|v| v >= 50.0).unwrap_or(false)) {
                        return true;
                    }
                }
                "transform" if value == "scale(0)" || value == "scale(0,0)" || value == "scale(0.0)" => return true,
                "max-height" | "height" if zero => zero_box = true,
                "overflow" | "overflow-y" if value == "hidden" => overflow_hidden = true,
                _ => {}
            }
        }
        zero_box && overflow_hidden
    }

    /// Text-only hidden (font-size:0 whitespace hack around banner
    /// images, color:transparent): text is invisible but images in
    /// the subtree still show, so only the media is kept.
    fn is_text_hidden(&self) -> bool {
        let Some(style) = self.attr("style") else { return false };
        style.split(';').any(|decl| {
            let Some((key, value)) = decl.split_once(':') else { return false };
            let key = key.trim().to_ascii_lowercase();
            let value = value.trim().trim_end_matches("!important").trim().to_ascii_lowercase();
            (key == "font-size" && is_zero_css_value(&value))
                || (key == "color" && value == "transparent")
        })
    }
}

fn is_zero_css_value(value: &str) -> bool {
    let v = value.trim().trim_end_matches("!important").trim();
    let num_end = v.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(v.len());
    if num_end == 0 {
        return false;
    }
    let unit = &v[num_end..];
    matches!(unit, "" | "px" | "em" | "rem" | "%" | "pt")
        && v[..num_end].parse::<f64>().map(|n| n == 0.0).unwrap_or(false)
}

const VOID_TAGS: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param",
    "source", "track", "wbr",
];
/// Elements whose subtree never carries readable mail content.
/// Content-bearing fallbacks (noscript/template/textarea/select/
/// svg/math/iframe/object/canvas) are NOT here: like the <form>
/// blank-mail bug, dropping the element dropped the message text
/// inside it. They render their children/text instead (see
/// render_block / render_inline). `head` stays: a closed head is
/// metadata; strip_non_content_html rescues body content that
/// malformed mail parked inside an unclosed/misnested head.
const SKIP_TAGS: &[&str] = &[
    "script", "style", "head", "link", "meta", "base",
];

/// Named entities mail actually uses (quotes, currency, symbols).
/// Unknown names stay literal rather than vanishing.
fn named_entity(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" | "#39" => '\'',
        "nbsp" => ' ',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "hellip" => '…',
        "mdash" => '—',
        "ndash" => '–',
        "laquo" => '«',
        "raquo" => '»',
        "middot" => '·',
        "bull" => '•',
        "rsquo" => '’',
        "lsquo" => '‘',
        "rdquo" => '”',
        "ldquo" => '“',
        "sbquo" => '‚',
        "bdquo" => '„',
        "prime" => '′',
        "Prime" => '″',
        "deg" => '°',
        "plusmn" => '±',
        "times" => '×',
        "divide" => '÷',
        "euro" => '€',
        "pound" => '£',
        "yen" => '¥',
        "cent" => '¢',
        "curren" => '¤',
        "sect" => '§',
        "para" => '¶',
        "micro" => 'µ',
        "iexcl" => '¡',
        "iquest" => '¿',
        "szlig" => 'ß',
        "agrave" => 'à',
        "aacute" => 'á',
        "eacute" => 'é',
        "egrave" => 'è',
        "ccedil" => 'ç',
        "ntilde" => 'ñ',
        "uuml" => 'ü',
        "ouml" => 'ö',
        "auml" => 'ä',
        "sup1" => '¹',
        "sup2" => '²',
        "sup3" => '³',
        "frac12" => '½',
        "frac14" => '¼',
        "frac34" => '¾',
        "ordf" => 'ª',
        "ordm" => 'º',
        "dagger" => '†',
        "Dagger" => '‡',
        "permil" => '‰',
        "lsaquo" => '‹',
        "rsaquo" => '›',
        "larr" => '←',
        "rarr" => '→',
        "uarr" => '↑',
        "darr" => '↓',
        "harr" => '↔',
        "minus" => '−',
        "lowast" => '∗',
        "radic" => '√',
        "infin" => '∞',
        "ne" => '≠',
        "le" => '≤',
        "ge" => '≥',
        "asymp" => '≈',
        "check" => '✓',
        "cross" => '✗',
        "star" => '★',
        "heart" => '♥',
        "phone" => '☎',
        "envelope" => '✉',
        "zwnj" => '\u{200c}',
        "zwj" => '\u{200d}',
        "shy" => '\u{00ad}',
        "Tab" => '\t',
        "NewLine" => '\n',
        "dollar" => '$',
        "percnt" => '%',
        "commat" => '@',
        "sol" => '/',
        "bsol" => '\\',
        "colon" => ':',
        "semi" => ';',
        "lpar" => '(',
        "rpar" => ')',
        "lbrack" => '[',
        "rbrack" => ']',
        "lcub" => '{',
        "rcub" => '}',
        "verbar" => '|',
        "quest" => '?',
        "excl" => '!',
        "num" => '#',
        "plus" => '+',
        "equals" => '=',
        "ast" => '*',
        "lowbar" => '_',
        "grave" => '`',
        "Hat" => '^',
        "tilde" => '~',
        "period" => '.',
        "comma" => ',',
        "hyphen" => '\u{2010}',
        "checkmark" => '✓',
        "starf" => '★',
        "female" => '♀',
        "male" => '♂',
        "spades" => '♠',
        "clubs" => '♣',
        "hearts" => '♥',
        "diams" => '♦',
        "sum" => '∑',
        "prod" => '∏',
        "int" => '∫',
        "alpha" => 'α',
        "beta" => 'β',
        "gamma" => 'γ',
        "delta" => 'δ',
        "epsilon" => 'ε',
        "theta" => 'θ',
        "lambda" => 'λ',
        "mu" => 'μ',
        "pi" => 'π',
        "sigma" => 'σ',
        "phi" => 'φ',
        "omega" => 'ω',
        "Omega" => 'Ω',
        "Delta" => 'Δ',
        _ => return None,
    })
}

/// Decode one entity at `s[i]` (which must be '&'): named/numeric
/// with ';', numeric without ';' (legacy bank mail), and legacy
/// named references without ';'. Returns (char, bytes consumed).
/// Byte-safe: entity syntax is ASCII, scanning never slices inside
/// a multi-byte character.
fn decode_entity_at(s: &str, i: usize) -> Option<(char, usize)> {
    let bytes = s.as_bytes();
    if bytes.get(i) != Some(&b'&') {
        return None;
    }
    let window_end = (i + 14).min(s.len());
    if let Some(semi) = bytes[i..window_end].iter().position(|&b| b == b';') {
        if let Some(entity) = s.get(i + 1..i + semi) {
            let decoded = named_entity(entity).or_else(|| {
                entity
                    .strip_prefix("#x")
                    .or_else(|| entity.strip_prefix("#X"))
                    .and_then(|h| u32::from_str_radix(h, 16).ok())
                    .or_else(|| entity.strip_prefix('#').and_then(|d| d.parse().ok()))
                    .and_then(char::from_u32)
            });
            if let Some(ch) = decoded {
                return Some((ch, semi + 1));
            }
        }
    }
    // Numeric reference without ';' (&#169 / &#xA9): browsers decode
    // it; leaving it literal garbled the amount/copyright line.
    let rest = &s[i + 1..];
    if let Some(hex) = rest.strip_prefix("#x").or_else(|| rest.strip_prefix("#X")) {
        let digits: usize = hex.bytes().take_while(|b| b.is_ascii_hexdigit()).count();
        if (1..=6).contains(&digits) {
            if let Some(ch) = u32::from_str_radix(&hex[..digits], 16).ok().and_then(char::from_u32) {
                return Some((ch, 1 + 2 + digits));
            }
        }
    } else if let Some(dec) = rest.strip_prefix('#') {
        let digits: usize = dec.bytes().take_while(|b| b.is_ascii_digit()).count();
        if (1..=7).contains(&digits) {
            if let Some(ch) = dec[..digits].parse::<u32>().ok().and_then(char::from_u32) {
                return Some((ch, 1 + 1 + digits));
            }
        }
    }
    // Legacy named entities without ';' (&amp &nbsp &copy followed by
    // space/punctuation/end) are common in old bank mail.
    for name in ["nbsp", "quot", "copy", "reg", "amp", "lt", "gt"] {
        if let Some(after) = rest.strip_prefix(name) {
            if after.is_empty()
                || after.starts_with(|c: char| c.is_whitespace() || !c.is_ascii_alphanumeric())
            {
                if let Some(ch) = named_entity(name) {
                    return Some((ch, 1 + name.len()));
                }
            }
        }
    }
    None
}

fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'&' {
            if let Some((ch, consumed)) = decode_entity_at(s, i) {
                out.push(ch);
                i += consumed;
                continue;
            }
        }
        let ch_len = s[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
        out.push_str(&s[i..i + ch_len]);
        i += ch_len;
    }
    out
}

/// Parse the attribute slice of a tag (` href="x" alt='y' width=600`).
fn parse_attrs(s: &str) -> Vec<(String, String)> {
    let bytes = s.as_bytes();
    let mut attrs = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        let start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'=' && bytes[i] != b'>' {
            i += 1;
        }
        if i == start {
            break;
        }
        let name = s[start..i].to_ascii_lowercase();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut value = String::new();
        if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
                let quote = bytes[i];
                i += 1;
                let vstart = i;
                while i < bytes.len() && bytes[i] != quote {
                    i += 1;
                }
                value = s[vstart..i].to_string();
                i = (i + 1).min(bytes.len());
            } else {
                let vstart = i;
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
                    i += 1;
                }
                value = s[vstart..i].to_string();
            }
        }
        if matches!(
            name.as_str(),
            "href" | "src" | "alt" | "title" | "colspan" | "rowspan" | "width" | "height"
                | "style" | "hidden" | "background" | "srcset" | "data-src" | "data-original"
                | "data-lazy-src" | "poster" | "value" | "type" | "selected" | "checked"
                | "data" | "placeholder" | "multiple" | "class" | "action" | "formaction"
                | "srcdoc" | "data-srcset" | "http-equiv" | "content" | "name" | "label"
                | "xlink:href"
        ) && attrs.len() < 16
        {
            attrs.push((name, decode_entities(&value)));
        }
    }
    attrs
}

/// Implicit closes HTML allows (`<tr><td>a<td>b<tr>…`): opening `name`
/// closes any of these still-open siblings.
fn implicit_closes(name: &str) -> &'static [&'static str] {
    match name {
        "tr" => &["tr", "td", "th"],
        "td" | "th" => &["td", "th"],
        "li" => &["li"],
        "p" => &["p"],
        "thead" | "tbody" | "tfoot" => &["thead", "tbody", "tfoot", "tr", "td", "th"],
        "option" => &["option"],
        _ => &[],
    }
}

fn parse_html_dom(html: &str) -> Vec<HtmlNode> {
    let mut nodes: Vec<HtmlNode> = vec![HtmlNode { name: "#root".into(), ..Default::default() }];
    let mut stack: Vec<usize> = vec![0];
    let bytes = html.as_bytes();
    let mut i = 0usize;
    let push_text = |nodes: &mut Vec<HtmlNode>, parent: usize, raw: &str| {
        if raw.is_empty() || nodes.len() > MAX_HTML_NODES {
            return;
        }
        let text = decode_entities(raw);
        if text.trim().is_empty() {
            // Keep a single space so inline neighbours do not fuse.
            if let Some(&last) = nodes[parent].children.last() {
                if nodes[last].name == "#text" {
                    if !nodes[last].text.ends_with(' ') {
                        nodes[last].text.push(' ');
                    }
                    return;
                }
            }
            let id = nodes.len();
            nodes.push(HtmlNode { name: "#text".into(), text: " ".into(), ..Default::default() });
            nodes[parent].children.push(id);
            return;
        }
        let id = nodes.len();
        nodes.push(HtmlNode { name: "#text".into(), text, ..Default::default() });
        nodes[parent].children.push(id);
    };
    while i < bytes.len() && nodes.len() <= MAX_HTML_NODES {
        if bytes[i] != b'<' {
            let start = i;
            while i < bytes.len() && bytes[i] != b'<' {
                i += 1;
            }
            let parent = *stack.last().unwrap_or(&0);
            push_text(&mut nodes, parent, &html[start..i]);
            continue;
        }
        if html[i..].starts_with("<!--") {
            match html[i + 4..].find("-->") {
                Some(end) => i += 4 + end + 3,
                None => break,
            }
            continue;
        }
        if html[i..].starts_with("<![CDATA[") {
            // XHTML mail: CDATA is literal text, not a declaration.
            let rest = &html[i + 9..];
            let (text, advance) = match rest.find("]]>") {
                Some(end) => (&rest[..end], 9 + end + 3),
                None => (rest, html.len() - i),
            };
            let parent = *stack.last().unwrap_or(&0);
            push_text(&mut nodes, parent, text);
            i += advance;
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
            // Literal '<' in text (or doctype / PI: skip to '>').
            if html[i..].starts_with("<!") || html[i..].starts_with("<?") {
                match html[i..].find('>') {
                    Some(end) => i += end + 1,
                    None => break,
                }
            } else {
                let parent = *stack.last().unwrap_or(&0);
                push_text(&mut nodes, parent, "<");
                i += 1;
            }
            continue;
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
        let self_closing = k > i && bytes[k - 1] == b'/';
        let attr_slice = &html[j..k];
        i = k + 1;
        if closing {
            if let Some(pos) = stack.iter().rposition(|&id| nodes[id].name == name) {
                stack.truncate(pos.max(1));
            }
            continue;
        }
        // Implicit sibling closes.
        let closes = implicit_closes(&name);
        if !closes.is_empty() {
            while stack.len() > 1 && closes.contains(&nodes[*stack.last().unwrap()].name.as_str()) {
                stack.pop();
            }
        }
        let parent = *stack.last().unwrap_or(&0);
        let id = nodes.len();
        nodes.push(HtmlNode { name: name.clone(), attrs: parse_attrs(attr_slice), ..Default::default() });
        nodes[parent].children.push(id);
        if !self_closing && !VOID_TAGS.contains(&name.as_str()) {
            stack.push(id);
        }
    }
    nodes
}

fn node_text(nodes: &[HtmlNode], id: usize, cap: usize) -> String {
    // Iterative subtree text (depth-safe for poison nesting).
    let mut out = String::new();
    let mut stack = vec![id];
    while let Some(cur) = stack.pop() {
        let node = &nodes[cur];
        if node.name == "#text" {
            out.push_str(&node.text);
            out.push(' ');
            if out.len() > cap {
                break;
            }
        } else {
            for &child in node.children.iter().rev() {
                stack.push(child);
            }
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Subtree text with original whitespace (for <pre>).
fn raw_text(nodes: &[HtmlNode], id: usize, cap: usize) -> String {
    let mut out = String::new();
    let mut stack = vec![id];
    while let Some(cur) = stack.pop() {
        let node = &nodes[cur];
        if node.name == "#text" {
            out.push_str(&node.text);
            if out.len() > cap {
                break;
            }
        } else if node.name == "br" {
            out.push('\n');
        } else {
            for &child in node.children.iter().rev() {
                stack.push(child);
            }
        }
    }
    out
}

fn subtree_has(nodes: &[HtmlNode], id: usize, name: &str) -> bool {
    let mut stack: Vec<usize> = nodes[id].children.clone();
    while let Some(cur) = stack.pop() {
        if nodes[cur].name == name {
            return true;
        }
        stack.extend(nodes[cur].children.iter().copied());
    }
    false
}

fn escape_md_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if matches!(ch, '\\' | '`' | '*' | '_' | '[' | ']') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn collapse_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// URL safe to put inside Markdown `(...)`: only http/https/mailto,
/// cid:, data:image, and local /api/ paths; spaces/parens encoded.
fn md_url(raw: &str) -> Option<String> {
    let url = raw.trim();
    if url.is_empty() || url.chars().count() > 4096 {
        return None;
    }
    let lower = url.to_ascii_lowercase();
    // Relative URL + <base href>: resolve instead of dropping the
    // link/image (bank mail ships base + relative banner/pay links).
    let has_scheme = lower.contains("://")
        || lower.starts_with("mailto:")
        || lower.starts_with("tel:")
        || lower.starts_with("sms:")
        || lower.starts_with("cid:")
        || lower.starts_with("data:")
        || lower.starts_with("javascript:")
        || url.starts_with('#')
        || url.starts_with("//");
    if !has_scheme {
        let base = BASE_HREF.with(|b| b.borrow().clone()).unwrap_or_default();
        if !base.is_empty() {
            if let Some(resolved) = resolve_relative_url(&base, url) {
                return md_url(&resolved);
            }
        }
    }
    let ok = lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("//")
        || lower.starts_with("mailto:")
        || lower.starts_with("tel:")
        || lower.starts_with("sms:")
        || url.starts_with('#')
        || lower.starts_with("cid:")
        || url.starts_with("/api/")
        || (lower.starts_with("data:image/") && url.len() <= 300_000);
    if !ok || url.chars().any(|c| c.is_control()) {
        return None;
    }
    Some(
        url.replace(' ', "%20")
            .replace('(', "%28")
            .replace(')', "%29")
            .replace('<', "%3C")
            .replace('>', "%3E"),
    )
}

fn resolve_relative_url(base: &str, rel: &str) -> Option<String> {
    let rel = rel.trim();
    if rel.is_empty() || rel.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    let scheme_end = base.find("://")? + 3;
    let authority_end = base[scheme_end..].find('/').map(|i| scheme_end + i).unwrap_or(base.len());
    if let Some(path) = rel.strip_prefix('/') {
        return Some(format!("{}/{path}", &base[..authority_end]));
    }
    // Base directory: everything up to the last '/' in the path.
    let dir = match base.rfind('/') {
        Some(i) if i >= authority_end => &base[..=i],
        _ => return Some(format!("{base}/{rel}")),
    };
    let mut segments: Vec<&str> = dir[scheme_end..].split('/').filter(|seg| !seg.is_empty()).collect();
    // segments[0] is the authority; keep it pinned.
    for part in rel.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if segments.len() > 1 {
                    segments.pop();
                }
            }
            other => segments.push(other),
        }
    }
    Some(format!("{}{}", &base[..scheme_end], segments.join("/")))
}

/// First candidate URL of a srcset value (`a.png 1x, b.png 2x`).
fn srcset_first(srcset: &str) -> Option<String> {
    let first = srcset.split(',').next()?.trim();
    let url = first.split_whitespace().next()?;
    if url.is_empty() { None } else { Some(url.to_string()) }
}

/// Effective image source: src, else lazy-load data-src, else the
/// first srcset candidate. A data: placeholder src (1px gif) with a
/// real data-src is the lazy-load pattern; the real URL wins.
fn image_src(node: &HtmlNode) -> Option<String> {
    let src = node.attr("src").unwrap_or("").trim().to_string();
    let lazy = ["data-src", "data-original", "data-lazy-src"]
        .iter()
        .find_map(|n| node.attr(n))
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
    if src.is_empty() || (src.to_ascii_lowercase().starts_with("data:") && lazy.is_some()) {
        if let Some(lazy) = lazy {
            return Some(lazy);
        }
    }
    if !src.is_empty() {
        return Some(src);
    }
    node.attr("srcset")
        .and_then(srcset_first)
        .or_else(|| node.attr("data-srcset").and_then(srcset_first))
        .or_else(|| node.attr("href").map(|v| v.trim().to_string()).filter(|v| !v.is_empty()))
        .or_else(|| node.attr("xlink:href").map(|v| v.trim().to_string()).filter(|v| !v.is_empty()))
}

fn image_markdown(node: &HtmlNode) -> String {
    let alt = collapse_ws(node.attr("alt").unwrap_or(""));
    let alt = if alt.is_empty() {
        collapse_ws(node.attr("title").unwrap_or(""))
    } else {
        alt
    };
    let alt = if alt.is_empty() { "圖片".to_string() } else { alt };
    // Tracking pixels: 1x1 (or 0) remote images carry no content.
    let dim = |n: &str| node.attr(n).and_then(|v| v.trim().trim_end_matches("px").parse::<f64>().ok());
    if let (Some(w), Some(h)) = (dim("width"), dim("height")) {
        if w <= 1.0 && h <= 1.0 {
            return String::new();
        }
    }
    match image_src(node).as_deref().and_then(md_url) {
        Some(url) => format!("![{}]({})", escape_md_text(&alt), url),
        // No usable source: keep a visible placeholder instead of
        // silently dropping the image.
        None => format!("【圖片：{}】", escape_md_text(&alt)),
    }
}

/// `background=` attribute / CSS background-image on layout cells is
/// how some bank banners ship; surface it as a Markdown image.
fn background_image_markdown(node: &HtmlNode) -> Option<String> {
    let mut candidates: Vec<String> = Vec::new();
    if let Some(bg) = node.attr("background") {
        candidates.push(bg.to_string());
    }
    if let Some(style) = node.attr("style") {
        let lower = style.to_ascii_lowercase();
        if let Some(pos) = lower.find("url(") {
            let rest = &style[pos + 4..];
            let end = rest.find(')').unwrap_or(rest.len());
            candidates.push(rest[..end].trim().trim_matches(|c| c == '"' || c == '\'').to_string());
        }
    }
    for cand in candidates {
        if let Some(url) = md_url(&cand) {
            return Some(format!("![圖片]({url})"));
        }
    }
    None
}

const INLINE_TAGS: &[&str] = &[
    "#text", "a", "abbr", "acronym", "b", "bdi", "bdo", "big", "br", "cite", "code", "data",
    "del", "dfn", "em", "font", "i", "img", "ins", "kbd", "label", "mark", "nobr", "output",
    "q", "rp", "rt", "ruby", "s", "samp", "small", "span", "strike", "strong", "sub", "sup",
    "time", "tt", "u", "var", "wbr",
];

fn input_markdown(node: &HtmlNode) -> String {
    let kind = node.attr("type").unwrap_or("text").to_ascii_lowercase();
    match kind.as_str() {
        "hidden" => String::new(),
        "password" => {
            if node.attr("value").is_some_and(|v| !v.is_empty()) {
                "••••••".to_string()
            } else {
                String::new()
            }
        }
        "checkbox" | "radio" => {
            let mark = if node.attr("checked").is_some() { "☑" } else { "☐" };
            let value = collapse_ws(node.attr("value").unwrap_or(""));
            if value.is_empty() || value == "on" {
                mark.to_string()
            } else {
                format!("{mark} {}", escape_md_text(&value))
            }
        }
        "image" => image_markdown(node),
        // Value is content; with no value the placeholder is the
        // only label the field carries (驗證碼/金額欄位).
        _ => {
            let value = collapse_ws(node.attr("value").unwrap_or(""));
            let text = if value.is_empty() {
                collapse_ws(node.attr("placeholder").unwrap_or(""))
            } else {
                value
            };
            escape_md_text(&text)
        }
    }
}

fn select_text(nodes: &[HtmlNode], id: usize) -> String {
    fn collect(nodes: &[HtmlNode], id: usize, out: &mut Vec<(bool, String)>) {
        for &child in &nodes[id].children {
            match nodes[child].name.as_str() {
                "option" => {
                    let text = collapse_ws(&node_text(nodes, child, 1024));
                    if !text.is_empty() {
                        out.push((nodes[child].attr("selected").is_some(), text));
                    }
                }
                "optgroup" => collect(nodes, child, out),
                _ => {}
            }
        }
    }
    let mut options = Vec::new();
    collect(nodes, id, &mut options);
    let selected: Vec<&str> = options.iter().filter(|(sel, _)| *sel).map(|(_, t)| t.as_str()).collect();
    if nodes[id].attr("multiple").is_some() || selected.len() > 1 {
        // Multi-select: every chosen option is content, not just
        // the first (the rest vanished from the archived mail).
        if !selected.is_empty() {
            return selected.join("、");
        }
    }
    if let Some(first_selected) = selected.first() {
        return first_selected.to_string();
    }
    options.first().map(|(_, t)| t.clone()).unwrap_or_default()
}

/// Media inside a text-hidden (font-size:0 / color:transparent)
/// subtree: the banner image shows in a browser even though its
/// caption text does not, so keep the media, drop the text.
fn collect_media_markdown(nodes: &[HtmlNode], id: usize) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut stack: Vec<usize> = vec![id];
    while let Some(cur) = stack.pop() {
        let node = &nodes[cur];
        if SKIP_TAGS.contains(&node.name.as_str()) || node.is_hidden() {
            continue;
        }
        match node.name.as_str() {
            "img" | "image" => {
                let md = image_markdown(node);
                if !md.is_empty() {
                    parts.push(md);
                }
            }
            "video" | "audio" => {
                if let Some(poster) = node.attr("poster").and_then(md_url) {
                    parts.push(format!("![影片預覽]({poster})"));
                }
            }
            _ => stack.extend(node.children.iter().rev().copied()),
        }
    }
    parts.join("\n\n")
}

fn render_inline_children(nodes: &[HtmlNode], id: usize, depth: usize) -> String {
    let mut out = String::new();
    for &child in &nodes[id].children {
        out.push_str(&render_inline(nodes, child, depth));
    }
    out
}

fn render_inline(nodes: &[HtmlNode], id: usize, depth: usize) -> String {
    let node = &nodes[id];
    if SKIP_TAGS.contains(&node.name.as_str()) || node.is_hidden() {
        return String::new();
    }
    if node.is_text_hidden() {
        return collect_media_markdown(nodes, id);
    }
    if depth > MAX_RENDER_DEPTH {
        return escape_md_text(&collapse_ws(&node_text(nodes, id, 4096)));
    }
    match node.name.as_str() {
        "#text" => escape_md_text(&node.text.replace('\u{a0}', " ")),
        "br" => "\n".to_string(),
        "wbr" => String::new(),
        "img" | "image" => image_markdown(node),
        "embed" => match node.attr("src").and_then(md_url) {
            Some(url) => format!("[嵌入內容]({url})"),
            None => String::new(),
        },
        "button" => {
            let inner = render_inline_children(nodes, id, depth + 1);
            let text = if inner.trim().is_empty() {
                escape_md_text(&collapse_ws(node.attr("value").unwrap_or("")))
            } else {
                inner.trim().to_string()
            };
            match node.attr("formaction").and_then(md_url) {
                Some(url) if !text.is_empty() => format!("[{text}]({url})"),
                Some(url) => format!("[表單連結]({url})"),
                None => text,
            }
        }
        // Form controls carry content in legacy/bank mail (amounts,
        // codes, chosen options). Render the value as text; hidden
        // fields stay hidden, passwords stay masked.
        "input" => input_markdown(node),
        "textarea" => {
            let text = collapse_ws(&node_text(nodes, id, 8192));
            let text = if text.is_empty() {
                collapse_ws(node.attr("placeholder").unwrap_or(""))
            } else {
                text
            };
            escape_md_text(&text)
        }
        "select" => escape_md_text(&select_text(nodes, id)),
        "area" => {
            let alt = collapse_ws(node.attr("alt").unwrap_or(""));
            match node.attr("href").and_then(md_url) {
                Some(url) if !alt.is_empty() => format!("[{}]({})", escape_md_text(&alt), url),
                _ => escape_md_text(&alt),
            }
        }
        "a" => {
            let inner = render_inline_children(nodes, id, depth + 1);
            let inner_trim = inner.trim();
            match node.attr("href").and_then(md_url) {
                Some(url) => {
                    if inner_trim.is_empty() {
                        format!("[{}]({})", escape_md_text(&url), url)
                    } else {
                        format!("[{}]({})", inner_trim, url)
                    }
                }
                None => inner,
            }
        }
        "strong" | "b" => {
            let inner = render_inline_children(nodes, id, depth + 1);
            let t = inner.trim();
            if t.is_empty() { inner } else { format!("**{t}**") }
        }
        "em" | "i" => {
            let inner = render_inline_children(nodes, id, depth + 1);
            let t = inner.trim();
            if t.is_empty() { inner } else { format!("*{t}*") }
        }
        "del" | "s" => {
            let inner = render_inline_children(nodes, id, depth + 1);
            let t = inner.trim();
            if t.is_empty() { inner } else { format!("~~{t}~~") }
        }
        "code" => {
            let text = collapse_ws(&node_text(nodes, id, 4096));
            if text.is_empty() { String::new() } else { format!("`{}`", text.replace('`', "'")) }
        }
        _ if INLINE_TAGS.contains(&node.name.as_str()) => {
            render_inline_children(nodes, id, depth + 1)
        }
        // Block content in an inline context (table cell, heading):
        // keep structure, flatten paragraph breaks to <br>.
        _ => {
            let block = render_block(nodes, id, depth + 1);
            block.trim().replace("\n\n", "<br>").replace('\n', "<br>")
        }
    }
}

fn render_block_children(nodes: &[HtmlNode], id: usize, depth: usize) -> String {
    let mut blocks: Vec<String> = Vec::new();
    let mut inline_buf = String::new();
    let flush = |blocks: &mut Vec<String>, buf: &mut String| {
        let text = buf.trim().to_string();
        buf.clear();
        if !text.is_empty() {
            blocks.push(text);
        }
    };
    for &child in &nodes[id].children {
        let cnode = &nodes[child];
        if SKIP_TAGS.contains(&cnode.name.as_str()) || cnode.is_hidden() {
            continue;
        }
        if cnode.is_text_hidden() {
            flush(&mut blocks, &mut inline_buf);
            let media = collect_media_markdown(nodes, child);
            if !media.trim().is_empty() {
                blocks.push(media);
            }
            continue;
        }
        if INLINE_TAGS.contains(&cnode.name.as_str()) {
            inline_buf.push_str(&render_inline(nodes, child, depth + 1));
        } else {
            flush(&mut blocks, &mut inline_buf);
            let rendered = render_block(nodes, child, depth + 1);
            if !rendered.trim().is_empty() {
                blocks.push(rendered.trim().to_string());
            }
        }
    }
    flush(&mut blocks, &mut inline_buf);
    blocks.join("\n\n")
}

fn render_block(nodes: &[HtmlNode], id: usize, depth: usize) -> String {
    let node = &nodes[id];
    if SKIP_TAGS.contains(&node.name.as_str()) || node.is_hidden() {
        return String::new();
    }
    if node.is_text_hidden() {
        return collect_media_markdown(nodes, id);
    }
    if depth > MAX_RENDER_DEPTH {
        return escape_md_text(&collapse_ws(&node_text(nodes, id, 8192)));
    }
    let bg = background_image_markdown(node);
    let body = match node.name.as_str() {
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
            let level = node.name[1..].parse::<usize>().unwrap_or(2);
            let inner = collapse_ws(&render_inline_children(nodes, id, depth + 1));
            if inner.is_empty() { String::new() } else { format!("{} {}", "#".repeat(level), inner) }
        }
        "hr" => "---".to_string(),
        "pre" => {
            let text = raw_text(nodes, id, 64 * 1024);
            let text = text.trim_matches('\n');
            if text.trim().is_empty() {
                String::new()
            } else {
                format!("```\n{text}\n```")
            }
        }
        "blockquote" => {
            let inner = render_block_children(nodes, id, depth + 1);
            inner.lines().map(|l| if l.is_empty() { ">".to_string() } else { format!("> {l}") }).collect::<Vec<_>>().join("\n")
        }
        // Fallback-content elements: children are the readable
        // version when the embed cannot run (mail never runs it).
        "noscript" | "template" | "svg" | "math" | "canvas" | "details" | "figure" | "map"
        | "fieldset" => {
            render_block_children(nodes, id, depth + 1)
        }
        "form" => {
            // Unwrapping the form must not lose where it submits:
            // the action is often the payment/landing link itself.
            let inner = render_block_children(nodes, id, depth + 1);
            match node.attr("action").and_then(md_url) {
                Some(url) if !inner.contains(&url) => {
                    if inner.trim().is_empty() {
                        format!("[表單連結]({url})")
                    } else {
                        format!("{inner}\n\n[表單連結]({url})")
                    }
                }
                _ => inner,
            }
        }
        "button" => render_inline(nodes, id, depth + 1),
        "embed" => match node.attr("src").and_then(md_url) {
            Some(url) => format!("[嵌入內容]({url})"),
            None => String::new(),
        },
        "image" => image_markdown(node),
        "picture" => {
            let inner = render_block_children(nodes, id, depth + 1);
            if inner.contains("![") {
                inner
            } else {
                // <source srcset> only, no <img>: surface the image.
                let from_source = node.children.iter().find_map(|&c| {
                    if nodes[c].name == "source" {
                        nodes[c]
                            .attr("srcset")
                            .and_then(srcset_first)
                            .or_else(|| nodes[c].attr("data-srcset").and_then(srcset_first))
                            .or_else(|| nodes[c].attr("src").map(|v| v.to_string()))
                    } else {
                        None
                    }
                });
                match from_source.as_deref().and_then(md_url) {
                    Some(url) => format!("![圖片]({url})"),
                    None => inner,
                }
            }
        }
        "textarea" => {
            let text = collapse_ws(&node_text(nodes, id, 8192));
            let text = if text.is_empty() {
                collapse_ws(node.attr("placeholder").unwrap_or(""))
            } else {
                text
            };
            escape_md_text(&text)
        }
        "select" => escape_md_text(&select_text(nodes, id)),
        "input" => input_markdown(node),
        "iframe" | "object" => {
            let inner = render_block_children(nodes, id, depth + 1);
            if !inner.trim().is_empty() {
                inner
            } else if let Some(srcdoc) = node.attr("srcdoc") {
                // srcdoc carries the whole embedded document inline;
                // its text is the content, not a blocked embed.
                let text = html_to_plain_text(srcdoc);
                let text: String = text.chars().take(4000).collect();
                if text.trim().is_empty() {
                    String::new()
                } else {
                    text.trim().to_string()
                }
            } else {
                let param_src = node.children.iter().find_map(|&c| {
                    if nodes[c].name == "param" {
                        nodes[c].attr("value")
                    } else {
                        None
                    }
                });
                let src = node.attr("src").or_else(|| node.attr("data")).or(param_src).unwrap_or("");
                match md_url(src) {
                    Some(url) => format!("[嵌入內容]({url})"),
                    None => String::new(),
                }
            }
        }
        "video" | "audio" => {
            let mut parts: Vec<String> = Vec::new();
            if let Some(poster) = node.attr("poster").and_then(md_url) {
                parts.push(format!("![影片預覽]({poster})"));
            }
            let label = if node.name == "video" { "影片" } else { "音訊" };
            let src = node.attr("src").map(|v| v.to_string()).or_else(|| {
                node.children.iter().find_map(|&c| {
                    if nodes[c].name == "source" {
                        nodes[c].attr("src").map(|v| v.to_string())
                    } else {
                        None
                    }
                })
            });
            if let Some(url) = src.as_deref().and_then(md_url) {
                parts.push(format!("[{label}]({url})"));
            }
            let inner = render_block_children(nodes, id, depth + 1);
            if !inner.trim().is_empty() {
                parts.push(inner.trim().to_string());
            }
            parts.join("\n\n")
        }
        "frameset" => render_block_children(nodes, id, depth + 1),
        "frame" => match node.attr("src").and_then(md_url) {
            Some(url) => format!("[框架內容]({url})"),
            None => String::new(),
        },
        "ul" | "ol" => render_list(nodes, id, depth),
        "table" => render_table(nodes, id, depth),
        _ => render_block_children(nodes, id, depth + 1),
    };
    match bg {
        Some(img) if !body.contains(&img) => {
            if body.trim().is_empty() { img } else { format!("{img}\n\n{body}") }
        }
        _ => body,
    }
}

fn render_list(nodes: &[HtmlNode], id: usize, depth: usize) -> String {
    let ordered = nodes[id].name == "ol";
    let mut lines: Vec<String> = Vec::new();
    let mut index = 0usize;
    for &child in &nodes[id].children {
        if nodes[child].is_hidden() || SKIP_TAGS.contains(&nodes[child].name.as_str()) {
            continue;
        }
        if nodes[child].name != "li" {
            // Invalid but common: nested list / text directly under
            // <ul>. Dropping it lost the nested items entirely.
            let rendered = if matches!(nodes[child].name.as_str(), "ul" | "ol") {
                render_list(nodes, child, depth + 1)
            } else {
                render_block(nodes, child, depth + 1)
            };
            for line in rendered.lines() {
                if line.trim().is_empty() {
                    lines.push(String::new());
                } else {
                    lines.push(format!("  {line}"));
                }
            }
            continue;
        }
        index += 1;
        let marker = if ordered { format!("{index}. ") } else { "- ".to_string() };
        let content = render_block_children(nodes, child, depth + 1);
        let mut first = true;
        for line in content.lines() {
            if first {
                lines.push(format!("{marker}{line}"));
                first = false;
            } else if line.is_empty() {
                lines.push(String::new());
            } else {
                lines.push(format!("  {line}"));
            }
        }
        if first {
            lines.push(marker.trim_end().to_string());
        }
    }
    lines.join("\n")
}

/// Direct rows of a table (through thead/tbody/tfoot, never into a
/// nested table). Each row is its direct td/th cells.
fn table_rows(nodes: &[HtmlNode], id: usize) -> Vec<Vec<usize>> {
    fn cells_of(nodes: &[HtmlNode], tr: usize) -> Vec<usize> {
        nodes[tr]
            .children
            .iter()
            .copied()
            .filter(|&c| matches!(nodes[c].name.as_str(), "td" | "th") && !nodes[c].is_hidden())
            .collect()
    }
    fn collect(nodes: &[HtmlNode], parent: usize, rows: &mut Vec<Vec<usize>>, depth: usize) {
        if depth > 8 {
            return;
        }
        let mut loose_cells: Vec<usize> = Vec::new();
        for &child in &nodes[parent].children {
            match nodes[child].name.as_str() {
                "tr" => {
                    if !loose_cells.is_empty() {
                        rows.push(std::mem::take(&mut loose_cells));
                    }
                    let cells = cells_of(nodes, child);
                    if !cells.is_empty() {
                        rows.push(cells);
                    }
                }
                // Cells with no <tr> (malformed bank tables).
                "td" | "th" if !nodes[child].is_hidden() => loose_cells.push(child),
                "thead" | "tbody" | "tfoot" => collect(nodes, child, rows, depth + 1),
                // <form>/<div> wrapped around rows is invalid HTML
                // that browsers foster-parent; descend so the rows
                // are not lost. Never into a nested table.
                "table" | "caption" | "colgroup" => {}
                _ if subtree_has(nodes, child, "tr") && !subtree_has(nodes, child, "table") => {
                    collect(nodes, child, rows, depth + 1)
                }
                _ => {}
            }
        }
        if !loose_cells.is_empty() {
            rows.push(loose_cells);
        }
    }
    let mut rows = Vec::new();
    collect(nodes, id, &mut rows, 0);
    rows
}

/// Text/block children of a table (or its sections/rows) that are
/// not cells: browsers foster-parent them out of the table, so
/// they are visible mail content. table_rows alone dropped them.
fn table_stray_content(nodes: &[HtmlNode], id: usize, depth: usize) -> Vec<String> {
    fn walk(nodes: &[HtmlNode], parent: usize, depth: usize, out: &mut Vec<String>) {
        for &child in &nodes[parent].children {
            let node = &nodes[child];
            if SKIP_TAGS.contains(&node.name.as_str()) || node.is_hidden() {
                continue;
            }
            match node.name.as_str() {
                "tr" | "thead" | "tbody" | "tfoot" => walk(nodes, child, depth, out),
                "td" | "th" | "caption" | "colgroup" | "col" => {}
                // Wrapper around rows: its rows render as the table.
                _ if subtree_has(nodes, child, "tr") && !subtree_has(nodes, child, "table") => {
                    walk(nodes, child, depth, out)
                }
                "#text" => {
                    let text = collapse_ws(&node.text);
                    if !text.is_empty() {
                        out.push(escape_md_text(&text));
                    }
                }
                _ => {
                    let rendered = if INLINE_TAGS.contains(&node.name.as_str()) {
                        render_inline(nodes, child, depth + 1)
                    } else {
                        render_block(nodes, child, depth + 1)
                    };
                    if !rendered.trim().is_empty() {
                        out.push(rendered.trim().to_string());
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(nodes, id, depth, &mut out);
    out
}

fn cell_inline(nodes: &[HtmlNode], cell: usize, depth: usize) -> String {
    // A cell holding block content: render blocks, then flatten to
    // one table-cell line with <br> breaks.
    let has_block = nodes[cell]
        .children
        .iter()
        .any(|&c| !INLINE_TAGS.contains(&nodes[c].name.as_str()));
    let raw = if has_block {
        render_block_children(nodes, cell, depth + 1)
    } else {
        render_inline_children(nodes, cell, depth + 1)
    };
    let raw = match background_image_markdown(&nodes[cell]) {
        Some(img) if !raw.contains(&img) => {
            if raw.trim().is_empty() { img } else { format!("{img} {raw}") }
        }
        _ => raw,
    };
    let mut parts: Vec<String> = Vec::new();
    for line in raw.lines() {
        let line = line.trim();
        if !line.is_empty() {
            parts.push(line.to_string());
        }
    }
    parts.join("<br>").replace('|', "\\|")
}

fn render_table(nodes: &[HtmlNode], id: usize, depth: usize) -> String {
    // <caption> is the table title; table_rows only sees tr/td.
    let caption = nodes[id]
        .children
        .iter()
        .find(|&&c| nodes[c].name == "caption")
        .map(|&c| render_block_children(nodes, c, depth + 1))
        .unwrap_or_default();
    let caption_prefix = if caption.trim().is_empty() {
        String::new()
    } else {
        format!("**{}**\n\n", collapse_ws(caption.trim()))
    };
    let mut rows = table_rows(nodes, id);
    if rows.is_empty() {
        let inner = render_block_children(nodes, id, depth + 1);
        return format!("{caption_prefix}{inner}");
    }
    // A single-cell first/last row spanning the table is a title /
    // footnote around a data table, not part of the grid.
    let mut prefix = caption_prefix;
    let stray = table_stray_content(nodes, id, depth);
    if !stray.is_empty() {
        prefix = format!("{prefix}{}\n\n", stray.join("\n\n"));
    }
    let mut suffix = String::new();
    if rows.len() >= 3 && rows[0].len() == 1 && rows[1].len() >= 2 {
        let title = render_block_children(nodes, rows[0][0], depth + 1);
        if !title.trim().is_empty() {
            prefix = format!("{prefix}{}\n\n", title.trim());
        }
        rows.remove(0);
    }
    if rows.len() >= 3 && rows[rows.len() - 1].len() == 1 && rows[rows.len() - 2].len() >= 2 {
        let foot = render_block_children(nodes, *rows.last().unwrap().first().unwrap(), depth + 1);
        if !foot.trim().is_empty() {
            suffix = format!("\n\n{}", foot.trim());
        }
        rows.pop();
    }

    // Drop all-empty rows and spacer columns (every cell empty or
    // a bare dash placeholder). Bank layout grids carry these as
    // gutters; keeping them produced GFM tables with mysterious
    // blank / "--" columns squeezing the real label/value columns
    // into one-character-wide strips.
    rows.retain(|row| {
        row.iter().any(|&c| {
            !node_text(nodes, c, 64).trim().is_empty()
                || subtree_has(nodes, c, "img")
                || background_image_markdown(&nodes[c]).is_some()
        })
    });
    if rows.is_empty() {
        return render_block_children(nodes, id, depth + 1);
    }
    let max_cols = rows.iter().map(|r| r.len()).max().unwrap_or(0);
    let keep_col: Vec<bool> = (0..max_cols)
        .map(|col| {
            rows.iter().any(|row| {
                row.get(col).is_some_and(|&c| {
                    let text = node_text(nodes, c, 64);
                    let text = text.trim();
                    !text.is_empty() && !matches!(text, "-" | "--" | "\u{2014}" | "\u{2013}")
                        || subtree_has(nodes, c, "img")
                        || background_image_markdown(&nodes[c]).is_some()
                })
            })
        })
        .collect();
    if keep_col.iter().any(|k| !k) {
        for row in &mut rows {
            let mut idx = 0usize;
            row.retain(|_| {
                let keep = keep_col.get(idx).copied().unwrap_or(true);
                idx += 1;
                keep
            });
        }
        rows.retain(|row| !row.is_empty());
        if rows.is_empty() {
            return format!("{prefix}{}", render_block_children(nodes, id, depth + 1));
        }
    }

    let cols = rows.iter().map(|r| r.len()).max().unwrap_or(0);
    let multi_col_rows = rows.iter().filter(|r| r.len() >= 2).count();
    let has_th = rows.iter().flatten().any(|&c| nodes[c].name == "th");
    let has_nested_table = rows.iter().flatten().any(|&c| subtree_has(nodes, c, "table"));
    let cell_texts: Vec<String> = rows.iter().flatten().map(|&c| node_text(nodes, c, 4096)).collect();
    let avg_len = if cell_texts.is_empty() {
        0
    } else {
        cell_texts.iter().map(|t| t.chars().count()).sum::<usize>() / cell_texts.len()
    };
    let non_empty = cell_texts.iter().filter(|t| !t.is_empty()).count();
    // Data table: a real grid of short cells with no nested layout
    // table inside. Layout tables (1 column, nested tables, long
    // prose cells) flatten below in document order.
    // A headerless grid wider than 4 columns is almost always a
    // layout table (label/value pairs repeated across spacer
    // columns), not data; flatten it to paragraphs instead of a
    // cramped pseudo-table. Real multi-column data carries <th>.
    let consistent_rows = rows.iter().filter(|r| r.len() == cols).count();
    let is_data = rows.len() >= 2
        && cols >= 2
        && multi_col_rows * 5 >= rows.len() * 3
        && consistent_rows * 2 >= rows.len()
        && !has_nested_table
        && avg_len <= 120
        && non_empty * 2 >= cell_texts.len()
        && (has_th || cols <= 4)
        && (has_th || rows.len() >= 3 || cols >= 3);

    if is_data {
        let rendered: Vec<Vec<String>> = rows
            .iter()
            .map(|row| {
                let mut cells: Vec<String> = row.iter().map(|&c| cell_inline(nodes, c, depth)).collect();
                cells.resize(cols, String::new());
                cells
            })
            .collect();
        // Header: the th row, or a first row of short labels.
        // Otherwise an empty header keeps every data row as data.
        let first_is_header = has_th
            || rendered[0].iter().all(|c| !c.is_empty() && c.chars().count() <= 30 && !c.chars().any(|ch| ch.is_ascii_digit()));
        let mut out = String::new();
        let (header, body_rows): (Vec<String>, &[Vec<String>]) = if first_is_header {
            (rendered[0].clone(), &rendered[1..])
        } else {
            (vec![String::new(); cols], &rendered[..])
        };
        out.push_str(&format!("| {} |\n", header.join(" | ")));
        out.push_str(&format!("|{}|\n", vec![" --- "; cols].join("|")));
        for row in body_rows {
            out.push_str(&format!("| {} |\n", row.join(" | ")));
        }
        return format!("{prefix}{}{suffix}", out.trim_end());
    }

    // Layout table: flatten in document order. A row of short
    // inline cells stays one line joined by ' | ' so label/value
    // pairs do not scatter; anything richer renders as blocks.
    let mut blocks: Vec<String> = Vec::new();
    if !prefix.trim().is_empty() {
        blocks.push(prefix.trim().to_string());
    }
    for row in &rows {
        let simple = row.len() >= 2
            && row.iter().all(|&c| {
                !subtree_has(nodes, c, "table")
                    && nodes[c].children.iter().all(|&ch| INLINE_TAGS.contains(&nodes[ch].name.as_str()))
                    && node_text(nodes, c, 512).chars().count() <= 120
            });
        if simple {
            let cells: Vec<String> = row
                .iter()
                .map(|&c| collapse_ws(&render_inline_children(nodes, c, depth + 1)))
                .filter(|c| !c.is_empty())
                .collect();
            if !cells.is_empty() {
                blocks.push(cells.join(" | "));
            }
            continue;
        }
        for &cell in row {
            let rendered = render_block_children(nodes, cell, depth + 1);
            if !rendered.trim().is_empty() {
                blocks.push(rendered.trim().to_string());
            }
            if let Some(img) = background_image_markdown(&nodes[cell]) {
                if !blocks.iter().any(|b| b.contains(&img)) {
                    blocks.insert(blocks.len().saturating_sub(1), img);
                }
            }
        }
    }
    if !suffix.trim().is_empty() {
        blocks.push(suffix.trim().to_string());
    }
    blocks.join("\n\n")
}

fn cleanup_markdown(md: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut blank_run = 0usize;
    for line in md.lines() {
        let line = line.trim_end();
        if line.trim().is_empty() {
            blank_run += 1;
            if blank_run <= 1 && !out.is_empty() {
                out.push(String::new());
            }
            continue;
        }
        blank_run = 0;
        out.push(line.to_string());
    }
    while out.last().map(|l| l.is_empty()).unwrap_or(false) {
        out.pop();
    }
    out.join("\n")
}

/// Extract a safe href from an `<a ...>` attribute slice for the
/// plain-text degrade path (layout-table mail would otherwise lose
/// every link). Only http/https/mailto, length-capped, no controls.
fn extract_href(attrs: &str) -> Option<String> {
    let lower = attrs.to_ascii_lowercase();
    let mut search_from = 0usize;
    loop {
        let rel = lower[search_from..].find("href")?;
        let at = search_from + rel;
        // Attribute name must not be a suffix of another name (data-href).
        let before_ok = at == 0
            || !matches!(lower.as_bytes()[at - 1], b'-' | b'_' | b'a'..=b'z' | b'0'..=b'9');
        let rest = attrs[at + 4..].trim_start();
        if before_ok {
            if let Some(rest) = rest.strip_prefix('=') {
                let rest = rest.trim_start();
                let value = if let Some(quoted) = rest.strip_prefix('"') {
                    quoted.split('"').next().unwrap_or("")
                } else if let Some(quoted) = rest.strip_prefix('\'') {
                    quoted.split('\'').next().unwrap_or("")
                } else {
                    rest.split(|c: char| c.is_whitespace() || c == '>').next().unwrap_or("")
                };
                let value = value.replace("&amp;", "&");
                let lower_value = value.to_ascii_lowercase();
                if (lower_value.starts_with("http://")
                    || lower_value.starts_with("https://")
                    || lower_value.starts_with("mailto:"))
                    && value.chars().count() <= 2048
                    && !value.chars().any(|c| c.is_control() || c.is_whitespace())
                {
                    return Some(value);
                }
                return None;
            }
        }
        search_from = at + 4;
    }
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
    let mut link_stack: Vec<Option<String>> = Vec::new();
    // Hidden subtrees (preheader display:none etc.) must not
    // resurrect through the degrade path: track open hidden tags.
    let mut hidden_stack: Vec<String> = Vec::new();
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
            if html[i..].starts_with("<![CDATA[") {
                let rest = &html[i + 9..];
                let (text, advance) = match rest.find("]]>") {
                    Some(end) => (&rest[..end], 9 + end + 3),
                    None => (rest, html.len() - i),
                };
                if hidden_stack.is_empty() {
                    out.push_str(&decode_entities(text));
                    chars += text.chars().count();
                }
                i += advance;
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
            // Hidden subtree tracking (void tags never open).
            if closing {
                if let Some(pos) = hidden_stack.iter().rposition(|t| t == &name) {
                    hidden_stack.truncate(pos);
                }
            } else if !VOID_TAGS.contains(&name.as_str()) && hidden_stack.len() < 64 {
                let attrs = parse_attrs(&html[j..k]);
                let probe = HtmlNode { name: name.clone(), attrs, ..Default::default() };
                if probe.is_hidden() || !hidden_stack.is_empty() && name == hidden_stack.last().map(|s| s.as_str()).unwrap_or("") {
                    hidden_stack.push(name.clone());
                }
            }
            if !hidden_stack.is_empty() {
                i = k + 1;
                continue;
            }
            if name == "a" {
                if closing {
                    if let Some(Some(href)) = link_stack.pop() {
                        chars += href.chars().count() + 3;
                        out.push_str(" (");
                        out.push_str(&href);
                        out.push(')');
                    }
                } else if link_stack.len() < 64 {
                    link_stack.push(extract_href(&html[j..k]));
                }
            } else if name == "img" && !closing {
                // Degrade path still keeps images as Markdown so a
                // banner is visible / remote-blocked, not dropped.
                let attrs = parse_attrs(&html[j..k]);
                let get = |n: &str| attrs.iter().find(|(k2, _)| k2 == n).map(|(_, v)| v.clone()).unwrap_or_default();
                let alt = collapse_ws(&get("alt"));
                let alt = if alt.is_empty() { collapse_ws(&get("title")) } else { alt };
                let alt = if alt.is_empty() { "圖片".to_string() } else { alt };
                let node = HtmlNode { name: "img".into(), attrs, ..Default::default() };
                let line = match image_src(&node).as_deref().and_then(md_url) {
                    Some(url) => format!("\n![{}]({})\n", escape_md_text(&alt), url),
                    None => format!("\n【圖片：{}】\n", escape_md_text(&alt)),
                };
                chars += line.chars().count();
                out.push_str(&line);
            } else if name == "input" && !closing {
                let attrs = parse_attrs(&html[j..k]);
                let node = HtmlNode { name: "input".into(), attrs, ..Default::default() };
                let text = input_markdown(&node);
                if !text.is_empty() {
                    chars += text.chars().count() + 1;
                    out.push_str(&text);
                    out.push(' ');
                }
            } else if name == "br" || BLOCK.contains(&name.as_str()) {
                out.push('\n');
                chars += 1;
            } else if matches!(name.as_str(), "td" | "th") && !closing {
                out.push_str(" | ");
                chars += 1;
            }
            i = k + 1;
            continue;
        }
        if bytes[i] == b'&' {
            if let Some((ch, consumed)) = decode_entity_at(html, i) {
                if hidden_stack.is_empty() {
                    out.push(ch);
                    chars += 1;
                }
                i += consumed;
                continue;
            }
        }
        let ch_len = html[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
        if hidden_stack.is_empty() {
            out.push_str(&html[i..i + ch_len]);
            chars += 1;
        }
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
    // Comments first: MSO conditional blocks may contain style/
    // table markup that must not leak, and a "</style>" inside a
    // comment must not end a real style block early. The revealed
    // form <!--[if !mso]><!--> ... <!--<![endif]--> keeps its
    // content because each comment marker is removed separately.
    let out = strip_html_comments(html);
    let out = strip_tag_blocks(&out, "head");
    let out = strip_tag_blocks(&out, "style");
    strip_tag_blocks(&out, "script")
    // <title> is handled by the parser: inside a closed <head> it
    // is skipped with the head; a body/svg title is visible text.
}

/// First block-level tag at/after `from` in `lower` (rescue point
/// when a non-content block is never closed: malformed mail with
/// an unclosed <head>/<style> used to truncate the whole body).
fn rescue_point(lower: &str, from: usize) -> Option<usize> {
    const BLOCKS: &[&str] = &[
        "<body", "<p", "<div", "<table", "<br", "<h1", "<h2", "<h3", "<h4", "<h5", "<h6",
        "<ul", "<ol", "<blockquote", "<form", "<center", "<section", "<article", "<pre",
        "<hr", "<img", "<a ",
    ];
    BLOCKS
        .iter()
        .filter_map(|tag| lower[from..].find(tag).map(|rel| from + rel))
        .min()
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
                // Misnested head: body content parked inside
                // <head>...</head> (browsers move it out). Keep
                // from the first block tag; drop only metadata
                // before it. Style/script content is never rescued
                // this way when properly closed.
                if tag == "head" {
                    if let Some(rescue) = rescue_point(&lower, body_start) {
                        if rescue < close_start {
                            cursor = rescue;
                            continue;
                        }
                    }
                }
                match lower[close_start..].find('>') {
                    Some(end_rel) => cursor = close_start + end_rel + 1,
                    None => {
                        cursor = html.len();
                    }
                }
            }
            None => {
                // Unclosed block: drop the tag (and any CSS/JS
                // preamble) up to the first block-level content
                // instead of truncating the rest of the mail.
                match rescue_point(&lower, body_start) {
                    Some(rescue) => cursor = rescue,
                    None => cursor = html.len(),
                }
            }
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
            None => {
                // Unclosed comment: rescue block content after it
                // instead of truncating the mail.
                let lower = rest.to_ascii_lowercase();
                match rescue_point(&lower, start + 4) {
                    Some(rescue) => rest = &rest[rescue..],
                    None => return out,
                }
            }
        }
    }
    out.push_str(rest);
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
    if email.from_all.len() > 1 {
        out.push_str(&format!("from_all: {}\n", yaml_contacts(&email.from_all)));
    }
    if !email.reply_to.is_empty() {
        out.push_str(&format!("reply_to: {}\n", yaml_contacts(&email.reply_to)));
    }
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
    let mut out = format!(
        "  - id: {}\n    name: {}\n    mime: {}\n    size: {}\n    kind: {}\n    office: {}\n",
        yaml_string(&att.id),
        yaml_string(&att.name),
        yaml_string(&att.mime),
        att.size,
        yaml_string(&att.kind),
        att.office
    );
    if let Some(cid) = &att.content_id {
        out.push_str(&format!("    content_id: {}\n", yaml_string(cid)));
    }
    out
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
    fn entity_window_cutting_multibyte_char_does_not_panic() {
        // Regression: the 13-byte entity window in html_to_plain_text
        // sliced &str at i+13, which panics when that offset lands
        // inside a multi-byte character (real Hotmail mail, 2026-12-28).
        // Sweep every offset of CJK / emoji text after '&'.
        for pad in 0..=16usize {
            let html = format!("<p>&{}中文測試🎉結尾</p>", "a".repeat(pad));
            let text = html_to_plain_text(&html);
            assert!(text.contains("中文測試🎉結尾"), "pad {pad}: {text}");
            // Valid entity followed by multi-byte text at every offset.
            let html = format!("<p>&amp;{}中文</p>", "x".repeat(pad));
            let text = html_to_plain_text(&html);
            assert!(text.contains('&') && text.contains("中文"), "pad {pad}: {text}");
            // Numeric entity, then multi-byte text.
            let html = format!("<p>&#x4e2d;{}文</p>", "y".repeat(pad));
            let text = html_to_plain_text(&html);
            assert!(text.contains('中') && text.contains('文'), "pad {pad}: {text}");
        }
        // Same content through the poison-mail degrade path.
        let mut html = String::new();
        for _ in 0..20 {
            html.push_str("<table><tr><td>");
        }
        html.push_str("&aaaaaaaa中文內容 &amp; 結尾");
        for _ in 0..20 {
            html.push_str("</td></tr></table>");
        }
        let md = html_to_markdown(&html);
        assert!(md.contains("中文內容 & 結尾"), "{md}");
    }

    #[test]
    fn branching_nested_tables_degrade_fast() {
        // Marketing layout mail: tables nested with branching. html2md
        // blows up exponentially on these even at depth <= 6 and small
        // byte size (real Hotmail mail: 36KB took 16-58s in release).
        fn nest(depth: usize, branch: usize) -> String {
            if depth == 0 {
                return "葉節點內容".to_string();
            }
            let mut out = String::from("<table>");
            for _ in 0..branch {
                out.push_str("<tr><td>");
                out.push_str(&nest(depth - 1, branch));
                out.push_str("</td></tr>");
            }
            out.push_str("</table>");
            out
        }
        for (depth, branch) in [(4usize, 3usize), (5, 2), (6, 2), (6, 3)] {
            let html = nest(depth, branch);
            let start = std::time::Instant::now();
            let md = html_to_markdown(&html);
            assert!(
                start.elapsed() < std::time::Duration::from_secs(2),
                "depth {depth} branch {branch} took {:?}",
                start.elapsed()
            );
            assert!(md.contains("葉節點內容"), "depth {depth} branch {branch}");
        }
    }

    #[test]
    fn plain_text_degrade_keeps_link_urls() {
        let html = "<p>看<a href=\"https://example.com/a?x=1&amp;y=2\">這裡</a>和<a href='javascript:alert(1)'>壞連結</a></p>";
        let text = html_to_plain_text(html);
        assert!(text.contains("這裡 (https://example.com/a?x=1&y=2)"), "{text}");
        assert!(!text.contains("javascript:"), "{text}");
    }

    #[test]
    fn normal_table_mail_still_converts_to_markdown_table() {
        let html = "<table><tr><th>項目</th><th>金額</th></tr><tr><td>午餐</td><td>120</td></tr></table><p>謝謝</p>";
        let md = html_to_markdown(html);
        assert!(md.contains("項目") && md.contains("午餐") && md.contains("謝謝"), "{md}");
        assert!(md.contains('|'), "table structure lost: {md}");
    }

    #[test]
    fn bank_layout_mail_keeps_banner_and_data_table() {
        // Synthetic bank-notification shape: layout tables nested
        // ~8 deep wrapping a remote banner image and a key/value
        // data table. The old depth>4 guard flattened this to
        // loose lines and dropped the image.
        let mut html = String::new();
        for _ in 0..7 {
            html.push_str("<table width=\"600\"><tr><td>");
        }
        html.push_str(
            "<table><tr><td><img src=\"https://bank.example/banner.png\" alt=\"銀行通知\" width=\"600\" height=\"120\"></td></tr>\
             <tr><td><p>您好，以下是本次通知明細：</p>\
             <table border=\"1\">\
             <tr><th>項目</th><th>內容</th></tr>\
             <tr><td>交易日期</td><td>2026-12-28</td></tr>\
             <tr><td>金額</td><td>NT$ 1,234</td></tr>\
             <tr><td>狀態</td><td>已完成</td></tr>\
             </table>\
             <p>如有疑問請洽客服。</p></td></tr></table>",
        );
        for _ in 0..7 {
            html.push_str("</td></tr></table>");
        }
        let md = html_to_markdown(&html);
        assert!(md.contains("![銀行通知](https://bank.example/banner.png)"), "{md}");
        assert!(md.contains("| 項目 | 內容 |"), "{md}");
        assert!(md.contains("| --- | --- |"), "{md}");
        assert!(md.contains("| 金額 | NT$ 1,234 |"), "{md}");
        // Document order: banner before table before closing text.
        assert!(md.find("banner.png").unwrap() < md.find("金額").unwrap());
        assert!(md.find("金額").unwrap() < md.find("客服").unwrap());
    }

    #[test]
    fn cid_and_remote_images_become_markdown_images() {
        let md = html_to_markdown(
            "<p>前</p><img src=\"cid:logo123@bank\" alt=\"標誌\">\
             <img src=\"https://cdn.example/x.png\" alt=\"\">\
             <img src=\"https://tracker.example/p.gif\" width=\"1\" height=\"1\" alt=\"\">\
             <div style=\"display:none\">隱藏預覽文字</div><p>後</p>",
        );
        assert!(md.contains("![標誌](cid:logo123@bank)"), "{md}");
        assert!(md.contains("![圖片](https://cdn.example/x.png)"), "{md}");
        assert!(!md.contains("tracker.example"), "tracking pixel kept: {md}");
        assert!(!md.contains("隱藏預覽文字"), "{md}");
    }

    #[test]
    fn many_layout_tables_still_convert() {
        // >40 tables used to degrade the whole mail to plain text.
        let mut html = String::new();
        for i in 0..60 {
            html.push_str(&format!("<table><tr><td>段落 {i}</td></tr></table>"));
        }
        html.push_str("<table><tr><th>欄</th><th>值</th></tr><tr><td>甲</td><td>乙</td></tr></table>");
        let start = std::time::Instant::now();
        let md = html_to_markdown(&html);
        assert!(start.elapsed() < std::time::Duration::from_secs(2));
        assert!(md.contains("| 甲 | 乙 |"), "{md}");
    }

    #[test]
    fn spacer_and_dash_columns_are_dropped_from_data_table() {
        // Bank key/value grid with gutter columns: empty cells and
        // "--" placeholders must not become GFM columns.
        let html = "<table>\
            <tr><td></td><td>客戶名稱：範例</td><td>系統通知時間：2026-12-23</td><td>--</td><td>--</td></tr>\
            <tr><td></td><td>交易類別：轉帳</td><td>金額：NT$ 100</td><td>--</td><td>--</td></tr>\
            <tr><td></td><td>狀態：成功</td><td>備註：無</td><td>--</td><td>--</td></tr>\
            </table>";
        let md = html_to_markdown(html);
        assert!(md.contains("| 客戶名稱：範例 | 系統通知時間：2026-12-23 |"), "{md}");
        assert!(!md.contains("| -- |"), "dash spacer column kept: {md}");
        // Every GFM row has exactly 2 columns (3 pipes); the empty
        // header row is hidden by the reader, not a spacer column.
        assert!(md.lines().all(|l| l.matches('|').count() == 3), "{md}");
    }

    #[test]
    fn wide_headerless_layout_grid_flattens_to_paragraphs() {
        // 5+ columns without <th>: layout, not data. Flatten in
        // document order instead of a cramped pseudo-table.
        let html = "<table>\
            <tr><td>甲一</td><td>乙一</td><td>丙一</td><td>丁一</td><td>戊一</td></tr>\
            <tr><td>甲二</td><td>乙二</td><td>丙二</td><td>丁二</td><td>戊二</td></tr>\
            <tr><td>甲三</td><td>乙三</td><td>丙三</td><td>丁三</td><td>戊三</td></tr>\
            </table>";
        let md = html_to_markdown(html);
        assert!(!md.contains("| ---"), "layout grid became a table: {md}");
        assert!(md.contains("甲一") && md.contains("戊三"), "{md}");
    }

    #[test]
    fn unclosed_non_content_blocks_do_not_blank_mail() {
        // Form-blank family: malformed mail missing </head> etc.
        // used to truncate everything after the opening tag.
        assert!(html_to_markdown("<html><head><title>T</title><body><p>HEAD後內容</p></body></html>").contains("HEAD後內容"));
        assert!(html_to_markdown("<p>前</p><style>.x{color:red}<p>STYLE後內容</p>").contains("STYLE後內容"));
        assert!(html_to_markdown("<p>前</p><script>var x=1;<p>SCRIPT後內容</p>").contains("SCRIPT後內容"));
        assert!(html_to_markdown("<p>前</p><!-- comment <p>COMMENT後內容</p>").contains("COMMENT後內容"));
        assert!(html_to_markdown("<head><p>HEAD內內容</p></head><p>後</p>").contains("HEAD內內容"));
        // Properly closed style/script still vanish with content.
        let md = html_to_markdown("<style>.x{}</style><script>alert(1)</script><p>正文</p>");
        assert!(md.contains("正文") && !md.contains("alert"), "{md}");
    }

    #[test]
    fn fallback_and_form_content_is_kept() {
        let md = html_to_markdown(
            "<form><p>金額</p><input value=\"12345\"><input type=\"hidden\" value=\"SECRET\">             <button>確認付款</button><select><option>甲</option><option selected>乙</option></select>             <textarea>文字區域</textarea></form>             <noscript><p>NOSCRIPT內容</p></noscript><template><p>TEMPLATE內容</p></template>             <svg><text>SVG文字</text></svg><iframe src=\"https://e.example\">IFRAME備援</iframe>             <object>OBJECT備援</object><video poster=\"https://e.example/p.jpg\" src=\"https://e.example/v.mp4\">VIDEO備援</video>",
        );
        for want in ["12345", "確認付款", "乙", "文字區域", "NOSCRIPT內容", "TEMPLATE內容", "SVG文字", "IFRAME備援", "OBJECT備援", "VIDEO備援", "v.mp4"] {
            assert!(md.contains(want), "missing {want}: {md}");
        }
        assert!(!md.contains("SECRET"), "hidden input leaked: {md}");
    }

    #[test]
    fn lists_tables_images_keep_content() {
        let md = html_to_markdown("<ul><li>甲</li><ul><li>巢狀乙</li></ul><li>丙</li></ul>");
        assert!(md.contains("巢狀乙"), "{md}");
        let md = html_to_markdown("<table><caption>表標題</caption><tr><th>欄一</th><th>欄二</th></tr><tr><td>甲</td><td>乙</td></tr><tr><td>丙</td><td>丁</td></tr></table>");
        assert!(md.contains("表標題") && md.contains("甲"), "{md}");
        let md = html_to_markdown("<table><tr><td background=\"https://e.example/banner.jpg\"></td></tr><tr><td>內容文字</td></tr></table>");
        assert!(md.contains("banner.jpg") && md.contains("內容文字"), "{md}");
        let md = html_to_markdown("<img srcset=\"https://e.example/a.png 1x\" alt=\"圖甲\"><img data-src=\"https://e.example/lazy.png\" src=\"data:image/gif;base64,R0lGOD\" alt=\"圖乙\">");
        assert!(md.contains("https://e.example/a.png") && md.contains("https://e.example/lazy.png"), "{md}");
        let md = html_to_markdown("<picture><source srcset=\"https://e.example/a.webp\"></picture>");
        assert!(md.contains("a.webp"), "{md}");
    }

    #[test]
    fn entities_pre_hidden_and_cdata() {
        let md = html_to_markdown("<p>&rsquo;引言&rdquo; &deg;C &euro;100 &amp 無分號</p>");
        assert!(md.contains("’引言”") && md.contains("°C") && md.contains("€100") && md.contains("& 無分號"), "{md}");
        let md = html_to_markdown("<pre>line1\n  indented\nline3</pre>");
        assert!(md.contains("line1\n  indented\nline3"), "{md}");
        // Hidden-only mail stays empty (plain degrade must not
        // resurrect the preheader); mso-hide/font-size:0 too.
        assert!(html_to_markdown("<div style=\"display:none\">只有隱藏</div>").trim().is_empty());
        let md = html_to_markdown("<div style=\"mso-hide:all\">MSO隱藏</div><div style=\"font-size:0\">零字體</div><p>正文</p>");
        assert!(md.contains("正文") && !md.contains("MSO隱藏") && !md.contains("零字體"), "{md}");
        assert!(html_to_markdown("<p>前</p><![CDATA[CDATA內容]]><p>後</p>").contains("CDATA內容"));
        let md = html_to_markdown("<a href=\"tel:+886212345678\">撥打電話</a>");
        assert!(md.contains("tel:+886212345678"), "{md}");
    }

    #[test]
    fn probe_slice_c_content_loss() {
        // select multiple / optgroup selected / placeholder / button value
        let md = html_to_markdown("<select multiple><option selected>甲選</option><option>乙</option><option selected>丙選</option></select>");
        assert!(md.contains("甲選") && md.contains("丙選"), "multiple select: {md}");
        let md = html_to_markdown("<select><optgroup label=\"一\"><option>第一組</option></optgroup><optgroup label=\"二\"><option selected>第二組選</option></optgroup></select>");
        assert!(md.contains("第二組選"), "optgroup selected: {md}");
        let md = html_to_markdown("<p>欄位</p><input placeholder=\"請輸入驗證碼\"><textarea placeholder=\"備註欄\"></textarea><button value=\"送出按鈕值\"></button>");
        assert!(md.contains("請輸入驗證碼") && md.contains("備註欄") && md.contains("送出按鈕值"), "placeholder/button value: {md}");
        // stray text inside table/tr (foster-parented by browsers)
        let md = html_to_markdown("<table>表格游離標題<tr><td>甲</td><td>乙</td></tr><tr>列游離文字<td>丙</td><td>丁</td></tr></table>");
        assert!(md.contains("表格游離標題") && md.contains("列游離文字"), "table stray: {md}");
        // data-srcset, svg image, iframe srcdoc, form action, meta refresh
        let md = html_to_markdown("<img data-srcset=\"https://e.example/ds.png 1x\" alt=\"圖\">");
        assert!(md.contains("https://e.example/ds.png"), "data-srcset: {md}");
        let md = html_to_markdown("<svg><image href=\"https://e.example/svg.png\"/></svg><p>正文</p>");
        assert!(md.contains("https://e.example/svg.png"), "svg image: {md}");
        let md = html_to_markdown("<iframe srcdoc=\"&lt;p&gt;SRCDOC內容&lt;/p&gt;\"></iframe>");
        assert!(md.contains("SRCDOC內容"), "srcdoc: {md}");
        let md = html_to_markdown("<form action=\"https://bank.example/pay\"><button>前往付款</button></form>");
        assert!(md.contains("https://bank.example/pay"), "form action: {md}");
        let md = html_to_markdown("<html><head><meta http-equiv=\"refresh\" content=\"0;url=https://bank.example/landing\"></head><body><p>正在轉址</p></body></html>");
        assert!(md.contains("https://bank.example/landing"), "meta refresh: {md}");
        // entities + hidden variants
        let md = html_to_markdown("<p>a&zwnj;b &dollar;5 &percnt; &commat;x &#169</p>");
        assert!(!md.contains("&zwnj;") && md.contains("$5") && md.contains("%") && md.contains("@x") && md.contains("©"), "entities: {md}");
        let md = html_to_markdown("<div style=\"opacity:0.0\">透明隱藏</div><div class=\"preheader\">預覽隱藏</div><div style=\"max-height:0;overflow:hidden\">摺疊隱藏</div><p>正文</p>");
        assert!(md.contains("正文") && !md.contains("透明隱藏") && !md.contains("預覽隱藏") && !md.contains("摺疊隱藏"), "hidden variants: {md}");
        // base href resolves relative link/image
        let md = html_to_markdown("<html><head><base href=\"https://bank.example/mail/\"></head><body><a href=\"pay.html\">付款頁</a><img src=\"banner.png\" alt=\"橫幅\"></body></html>");
        assert!(md.contains("https://bank.example/mail/pay.html") && md.contains("https://bank.example/mail/banner.png"), "base: {md}");
        // font-size:0 wrapper: caption text hidden, banner kept.
        let md = html_to_markdown("<div style=\"font-size:0\">隱藏說明<img src=\"https://e.example/banner.png\" alt=\"橫幅\"></div><p>正文</p>");
        assert!(md.contains("banner.png") && !md.contains("隱藏說明"), "font-size0 banner: {md}");
        let md = html_to_markdown("<embed src=\"https://e.example/movie.swf\"><p>正文</p>");
        assert!(md.contains("movie.swf"), "embed: {md}");
        let md = html_to_markdown("<table><form><tr><td>甲</td><td>乙</td></tr><tr><td>丙</td><td>丁</td></tr></form></table>");
        assert!(md.contains("甲") && md.contains("丁"), "form-wrapped rows: {md}");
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
