//! IMAP keyword encoding for label sync.
//!
//! Labels live on the server as IMAP keywords so a fresh install on another
//! computer rebuilds label definitions (name + color) and mounts from a
//! plain sync. IMAP keywords must be ASCII atoms (RFC 3501 `atom`), so the
//! label name is base64url-encoded UTF-8:
//!
//! ```text
//! $wma1-<base32(name)>-<rrggbb>
//! ```
//!
//! IMAP keywords are case-insensitive atoms and servers may normalize
//! their case (Stalwart lowercases them — verified live), so the payload
//! must survive case folding: base32 (a-z2-7) instead of base64, whose
//! mixed-case payload would be corrupted by lowercasing. Every character
//! used (`$`, alphanumerics, `-`) is atom-safe. A 40-char CJK name (the
//! local limit) encodes to ~205 chars total, which mainstream servers
//! accept as a keyword.
//!
//! Foreign keywords are never stripped: Thunderbird's `$label1..$label5`
//! are imported as named labels with Thunderbird's default colors, and
//! unknown keywords (e.g. `$NotPhishing`) are simply ignored locally and
//! left untouched on the server.
//!
//! Gmail note: Gmail IMAP does not allow creating custom keywords (its
//! labels are folders, exposed via `X-GM-LABELS`). That path is not
//! implemented; the sync layer detects the missing `\*` in
//! PERMANENTFLAGS and degrades to local-only labels. A future Gmail
//! backend would slot in beside this module.

/// Prefix marking a keyword as a WebMailA label (versioned for evolution).
pub const KEYWORD_PREFIX: &str = "$wma1-";

/// Encode a label name + `#RRGGBB` color as an IMAP keyword.
pub fn encode_label_keyword(name: &str, color: &str) -> String {
    let raw = color.trim().trim_start_matches('#');
    let hex = if raw.len() == 6 && raw.chars().all(|c| c.is_ascii_hexdigit()) {
        raw.to_ascii_lowercase()
    } else {
        "1e5b48".to_string()
    };
    format!("{KEYWORD_PREFIX}{}-{hex}", base32_encode(name.trim().as_bytes()))
}

/// Decode a WebMailA label keyword back to (name, `#RRGGBB`).
/// Returns `None` for foreign or malformed keywords.
pub fn decode_label_keyword(keyword: &str) -> Option<(String, String)> {
    // Keywords are ASCII atoms; anything else is foreign/malformed.
    // (Slicing a non-ASCII string at byte offsets below could otherwise
    // panic on a char boundary — server-supplied keywords are untrusted.)
    if !keyword.is_ascii() {
        return None;
    }
    // Servers may fold keyword case; prefix and payload are matched
    // case-insensitively (base32 payload is case-fold safe by design).
    let prefix = keyword.get(..KEYWORD_PREFIX.len())?;
    if !prefix.eq_ignore_ascii_case(KEYWORD_PREFIX) {
        return None;
    }
    let rest = keyword.get(KEYWORD_PREFIX.len()..)?;
    // Suffix is `-RRGGBB` (7 chars); the base64url payload itself may
    // contain '-', so split from the end.
    if rest.len() < 8 {
        return None;
    }
    let (payload, suffix) = rest.split_at(rest.len() - 7);
    let hex = suffix.strip_prefix('-')?;
    if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let bytes = base32_decode(payload)?;
    let name = String::from_utf8(bytes).ok()?;
    let name = name.trim().to_string();
    if name.is_empty() || name.chars().count() > 100 || name.chars().any(|c| c.is_control()) {
        return None;
    }
    Some((name, format!("#{}", hex.to_ascii_uppercase())))
}

pub fn is_label_keyword(keyword: &str) -> bool {
    decode_label_keyword(keyword).is_some()
}

/// Thunderbird's five built-in tag keywords and their default names/colors.
/// Imported as regular labels so mail tagged in Thunderbird shows up
/// labelled here; the `$labelN` keyword itself is left on the server.
pub const THUNDERBIRD_LABELS: &[(&str, &str, &str)] = &[
    ("$label1", "重要", "#FF0000"),
    ("$label2", "工作", "#FF7F00"),
    ("$label3", "個人", "#009900"),
    ("$label4", "待辦", "#3333FF"),
    ("$label5", "稍後", "#993399"),
];

/// (name, color) for a Thunderbird `$labelN` keyword, if it is one.
pub fn thunderbird_label(keyword: &str) -> Option<(&'static str, &'static str)> {
    THUNDERBIRD_LABELS
        .iter()
        .find(|(kw, _, _)| kw.eq_ignore_ascii_case(keyword))
        .map(|(_, name, color)| (*name, *color))
}

/// The Thunderbird keyword whose default name matches, used so removing
/// such a label locally also removes `$labelN` on the server (otherwise
/// the next sync would resurrect the mount).
pub fn thunderbird_keyword_for_name(name: &str) -> Option<&'static str> {
    THUNDERBIRD_LABELS
        .iter()
        .find(|(_, label_name, _)| label_name.eq_ignore_ascii_case(name.trim()))
        .map(|(kw, _, _)| *kw)
}

const B32: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";

fn base32_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(5) * 8);
    for chunk in bytes.chunks(5) {
        let mut buf = [0u8; 5];
        buf[..chunk.len()].copy_from_slice(chunk);
        let n = u64::from_be_bytes([0, 0, 0, buf[0], buf[1], buf[2], buf[3], buf[4]]);
        // 5 bytes = 40 bits = 8 base32 chars; emit only the chars that
        // carry real bits for a short final chunk (no padding).
        let chars = match chunk.len() {
            1 => 2,
            2 => 4,
            3 => 5,
            4 => 7,
            _ => 8,
        };
        for i in 0..chars {
            out.push(B32[((n >> (35 - 5 * i)) & 31) as usize] as char);
        }
    }
    out
}

fn base32_decode(input: &str) -> Option<Vec<u8>> {
    if input.is_empty() {
        return None;
    }
    let mut values = Vec::with_capacity(input.len());
    for ch in input.bytes() {
        let lower = ch.to_ascii_lowercase();
        values.push(B32.iter().position(|&c| c == lower)? as u64);
    }
    let mut out = Vec::with_capacity(values.len() * 5 / 8);
    for chunk in values.chunks(8) {
        // Valid unpadded lengths: 2,4,5,7,8 (1,3,6 cannot occur).
        let bytes = match chunk.len() {
            2 => 1,
            4 => 2,
            5 => 3,
            7 => 4,
            8 => 5,
            _ => return None,
        };
        // Reject non-canonical encodings: padding bits in the final
        // char of a short chunk must be zero, or two different keywords
        // would decode to the same label name.
        let unused_bits = chunk.len() * 5 - bytes * 8;
        if unused_bits > 0 {
            let last = chunk[chunk.len() - 1];
            if last & ((1u64 << unused_bits) - 1) != 0 {
                return None;
            }
        }
        let mut acc: u64 = 0;
        for (i, v) in chunk.iter().enumerate() {
            acc |= v << (35 - 5 * i);
        }
        let raw = acc.to_be_bytes();
        out.extend_from_slice(&raw[3..3 + bytes]);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(name: &str, color: &str) {
        let kw = encode_label_keyword(name, color);
        // IMAP atom safety: no atom-specials, no spaces, ASCII only.
        assert!(kw.is_ascii(), "{kw}");
        assert!(
            !kw.chars().any(|c| matches!(c, '(' | ')' | '{' | ' ' | '%' | '*' | '"' | '\\' | ']') || c.is_control()),
            "{kw}"
        );
        let (decoded_name, decoded_color) = decode_label_keyword(&kw).expect(&kw);
        assert_eq!(decoded_name, name.trim());
        assert_eq!(decoded_color, color.to_ascii_uppercase());
    }

    #[test]
    fn roundtrips_chinese_emoji_and_special_chars() {
        roundtrip("財務", "#C4952B");
        roundtrip("待處理 🚀", "#F26B3A");
        roundtrip("Q1/報價 (含稅) \"重要\"", "#3E7CB1");
        roundtrip("a-b_c$d", "#1E5B48");
        roundtrip("100% 完成*", "#8B6FB0");
    }

    #[test]
    fn roundtrips_long_cjk_name_within_reasonable_length() {
        let name = "專案".repeat(20); // 40 chars = local label name limit
        let kw = encode_label_keyword(&name, "#1E5B48");
        assert!(kw.len() <= 220, "keyword too long: {}", kw.len());
        assert_eq!(decode_label_keyword(&kw).unwrap().0, name);
    }

    #[test]
    fn rejects_foreign_and_malformed_keywords() {
        assert_eq!(decode_label_keyword("$label1"), None);
        assert_eq!(decode_label_keyword("$NotPhishing"), None);
        assert_eq!(decode_label_keyword("\\Seen"), None);
        assert_eq!(decode_label_keyword("$wma1-"), None);
        assert_eq!(decode_label_keyword("$wma1-!!!-ff0000"), None);
        assert_eq!(decode_label_keyword("$wma1-abc-xyzxyz"), None);
        assert_eq!(decode_label_keyword("$wma1-abcdef"), None);
        // A single base32 char cannot encode a byte.
        assert_eq!(decode_label_keyword("$wma1-a-ff0000"), None);
        assert!(!is_label_keyword("$label3"));
    }

    #[test]
    fn survives_server_case_folding() {
        // Stalwart lowercases keywords; other servers may uppercase.
        let kw = encode_label_keyword("客戶追蹤中", "#B23A48");
        for folded in [kw.to_ascii_lowercase(), kw.to_ascii_uppercase()] {
            let (name, color) = decode_label_keyword(&folded).expect(&folded);
            assert_eq!(name, "客戶追蹤中");
            assert_eq!(color, "#B23A48");
        }
    }

    #[test]
    fn thunderbird_mapping_both_ways() {
        assert_eq!(thunderbird_label("$label1"), Some(("重要", "#FF0000")));
        assert_eq!(thunderbird_label("$LABEL5"), Some(("稍後", "#993399")));
        assert_eq!(thunderbird_label("$label6"), None);
        assert_eq!(thunderbird_keyword_for_name("待辦"), Some("$label4"));
        assert_eq!(thunderbird_keyword_for_name("財務"), None);
    }

    #[test]
    fn non_ascii_keyword_is_rejected_without_panic() {
        // Byte-offset slicing used to panic on multi-byte boundaries.
        assert_eq!(decode_label_keyword("財務財務財務"), None);
        assert_eq!(decode_label_keyword("$wma1-財務財務-ff0000"), None);
        assert_eq!(decode_label_keyword("$wma1-abcdef-財務財務"), None);
        assert_eq!(decode_label_keyword("🚀🚀🚀🚀🚀🚀"), None);
        assert!(!is_label_keyword("$wma1-標籤-ff0000"));
    }

    #[test]
    fn invalid_color_falls_back() {
        let kw = encode_label_keyword("測試", "not-a-color");
        assert_eq!(decode_label_keyword(&kw).unwrap().1, "#1E5B48");
    }

    #[test]
    fn noncanonical_base32_alias_is_rejected() {
        // "a" encodes to a 2-char payload whose last char carries 2
        // padding bits; flipping them must not decode to the same label.
        let kw = encode_label_keyword("a", "#FF0000");
        let payload_start = KEYWORD_PREFIX.len();
        let mut alias = kw.clone().into_bytes();
        // last payload char is 8 chars before the end (-rrggbb = 7)
        let pos = alias.len() - 8;
        alias[pos] += 1; // flip a padding bit only
        let alias = String::from_utf8(alias).unwrap();
        assert_ne!(alias, kw);
        assert_eq!(decode_label_keyword(&alias), None, "{alias} vs {kw} at {payload_start}");
    }

}
