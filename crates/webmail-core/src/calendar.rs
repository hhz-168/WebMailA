//! Minimal iCalendar (RFC 5545) invite parsing and RSVP reply building.
//!
//! Deliberately hand-written instead of pulling in an icalendar crate: we only
//! need the first VEVENT's invite fields, RRULE is kept verbatim (not
//! expanded), and the original .ics is preserved as an attachment anyway.

use crate::model::{CalendarAttendee, CalendarInvite, Contact};
use chrono::Utc;

#[derive(Clone, Debug)]
struct IcsProperty {
    name: String,
    params: Vec<(String, String)>,
    value: String,
    /// Original unfolded line, e.g. `DTSTART;TZID=Asia/Taipei:20261225T100000`.
    raw_line: String,
}

impl IcsProperty {
    fn param(&self, name: &str) -> Option<&str> {
        self.params
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// Unfold continuation lines (RFC 5545 §3.1) and split name/params/value.
/// Parameter values may be quoted and contain ':' or ';'.
fn parse_properties(text: &str) -> Vec<IcsProperty> {
    let mut lines: Vec<String> = Vec::new();
    for raw in text.replace("\r\n", "\n").replace('\r', "\n").lines() {
        if (raw.starts_with(' ') || raw.starts_with('\t')) && !lines.is_empty() {
            // First char is an ASCII space/tab, so byte 1 is a boundary.
            let cont = raw[1..].to_string();
            lines.last_mut().unwrap().push_str(&cont);
        } else if !raw.trim().is_empty() {
            lines.push(raw.to_string());
        }
    }
    let mut out = Vec::new();
    for line in lines {
        // Find the ':' separating params from value, outside quotes.
        let mut in_quote = false;
        let mut split = None;
        for (i, ch) in line.char_indices() {
            match ch {
                '"' => in_quote = !in_quote,
                ':' if !in_quote => {
                    split = Some(i);
                    break;
                }
                _ => {}
            }
        }
        let Some(split) = split else { continue };
        let (head, value) = line.split_at(split);
        let value = &value[1..];
        let mut segments = split_unquoted(head, ';');
        if segments.is_empty() {
            continue;
        }
        let name = segments.remove(0).trim().to_ascii_uppercase();
        let mut params = Vec::new();
        for seg in segments {
            if let Some((k, v)) = seg.split_once('=') {
                params.push((
                    k.trim().to_ascii_uppercase(),
                    v.trim().trim_matches('"').to_string(),
                ));
            }
        }
        out.push(IcsProperty {
            name,
            params,
            value: value.to_string(),
            raw_line: line,
        });
    }
    out
}

fn split_unquoted(s: &str, delim: char) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut in_quote = false;
    for ch in s.chars() {
        match ch {
            '"' => {
                in_quote = !in_quote;
                cur.push(ch);
            }
            c if c == delim && !in_quote => {
                parts.push(cur.clone());
                cur.clear();
            }
            c => cur.push(c),
        }
    }
    parts.push(cur);
    parts
}

/// RFC 5545 TEXT unescaping: \\n \\, \\; \\\\.
fn unescape_text(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('n') | Some('N') => out.push('\n'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn escape_text(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace("\r\n", "\\n")
        .replace('\r', "\\n")
        .replace('\n', "\\n")
        .replace(',', "\\,")
        .replace(';', "\\;")
}

/// `mailto:ming@example.com` (any case, optional angle brackets) -> email.
fn mailto_email(value: &str) -> String {
    let v = value.trim().trim_matches(|c| c == '<' || c == '>');
    // Scheme is case-insensitive (MailTo: is legal); a ?subject= query
    // is not part of the address.
    let v = match v.get(..7) {
        Some(prefix) if prefix.eq_ignore_ascii_case("mailto:") => &v[7..],
        _ => v,
    };
    let v = v.split('?').next().unwrap_or(v);
    let v = v.trim().trim_matches(|c| c == '<' || c == '>');
    // Percent-encoded addresses (a%40example.com) decode to the mailbox.
    let bytes = v.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(byte) = u8::from_str_radix(&v[i + 1..i + 3], 16) {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).trim().to_string()
}

/// Convert an iCalendar DATE / DATE-TIME value into the stored ISO form.
/// Returns (iso, timezone, all_day).
fn convert_datetime(prop: &IcsProperty) -> (String, Option<String>, bool) {
    let value = prop.value.trim();
    let tzid = prop.param("TZID").map(|s| s.trim().trim_matches('"').to_string());
    let is_date = prop
        .param("VALUE")
        .map(|v| v.eq_ignore_ascii_case("DATE"))
        .unwrap_or(false)
        || (value.len() == 8 && value.chars().all(|c| c.is_ascii_digit()));
    // Malicious ICS may put multi-byte characters where digits belong;
    // slicing by byte offset would panic on a non-char-boundary, so the
    // digit positions must be verified ASCII before any slicing.
    let all_digits = |v: &str, ranges: &[(usize, usize)]| {
        v.is_ascii()
            && ranges
                .iter()
                .all(|&(a, b)| v.get(a..b).map(|s| s.bytes().all(|c| c.is_ascii_digit())).unwrap_or(false))
    };
    if is_date && value.len() == 8 && all_digits(value, &[(0, 8)])
        && chrono::NaiveDate::from_ymd_opt(
            value[0..4].parse().unwrap_or(0),
            value[4..6].parse().unwrap_or(0),
            value[6..8].parse().unwrap_or(0),
        )
        .is_some()
    {
        return (
            format!("{}-{}-{}", &value[0..4], &value[4..6], &value[6..8]),
            None,
            true,
        );
    }
    // DATE-TIME: YYYYMMDDTHHMMSS[Z]
    let (core, utc) = match value.strip_suffix('Z') {
        Some(rest) => (rest, true),
        None => (value, false),
    };
    if core.len() == 15
        && core.as_bytes().get(8) == Some(&b'T')
        && all_digits(core, &[(0, 8), (9, 15)])
        && chrono::NaiveDate::from_ymd_opt(
            core[0..4].parse().unwrap_or(0),
            core[4..6].parse().unwrap_or(0),
            core[6..8].parse().unwrap_or(0),
        )
        .is_some()
        && core[9..11].parse::<u32>().unwrap_or(99) < 24
        && core[11..13].parse::<u32>().unwrap_or(99) < 60
        && core[13..15].parse::<u32>().unwrap_or(99) < 60
    {
        let iso = format!(
            "{}-{}-{}T{}:{}:{}",
            &core[0..4],
            &core[4..6],
            &core[6..8],
            &core[9..11],
            &core[11..13],
            &core[13..15]
        );
        if utc {
            return (format!("{iso}Z"), Some("UTC".to_string()), false);
        }
        return (iso, tzid, false);
    }
    // Unrecognised shape: keep verbatim so the UI can still show something.
    (value.to_string(), tzid, false)
}

fn truncate_chars(value: String, max: usize) -> String {
    if value.chars().count() <= max {
        value
    } else {
        value.chars().take(max).collect()
    }
}

/// Parse the first VEVENT of an iCalendar payload into a structured invite.
/// The ICS `METHOD` property wins over the Content-Type `method` parameter
/// (`method_hint`): a CANCEL whose MIME part still says REQUEST must be
/// treated as cancelled, never as a live invite. The hint is only a
/// fallback when the payload carries no METHOD at all.
pub fn parse_calendar_invite(text: &str, method_hint: Option<&str>) -> Option<CalendarInvite> {
    let props = parse_properties(text);
    if !props.iter().any(|p| p.name == "BEGIN" && p.value.eq_ignore_ascii_case("VEVENT")) {
        return None;
    }
    let mut invite = CalendarInvite {
        uid: String::new(),
        method: String::new(),
        sequence: 0,
        summary: String::new(),
        dtstart: String::new(),
        dtend: None,
        dtstart_raw: None,
        dtend_raw: None,
        timezone: None,
        all_day: false,
        location: String::new(),
        organizer: None,
        attendees: Vec::new(),
        description: String::new(),
        status: String::new(),
        rrule: None,
        rsvp: None,
        superseded: false,
    };
    let mut in_event = false;
    // Nested components (VALARM etc.) carry their own DESCRIPTION /
    // SUMMARY-like properties that must not overwrite the event's.
    let mut sub_depth = 0usize;
    for prop in &props {
        match prop.name.as_str() {
            "BEGIN" if prop.value.eq_ignore_ascii_case("VEVENT") && !in_event => in_event = true,
            "BEGIN" if in_event => sub_depth += 1,
            "END" if sub_depth > 0 => sub_depth -= 1,
            "END" if prop.value.eq_ignore_ascii_case("VEVENT") => break,
            "METHOD" => {
                // ICS METHOD is authoritative over the MIME hint (see above);
                // first METHOD wins if a payload repeats it.
                if invite.method.is_empty() {
                    invite.method = truncate_chars(prop.value.trim().to_ascii_uppercase(), 32);
                }
            }
            _ if !in_event || sub_depth > 0 => {}
            "UID" => invite.uid = truncate_chars(prop.value.trim().to_string(), 500),
            "SEQUENCE" => invite.sequence = prop.value.trim().parse().unwrap_or(0),
            "SUMMARY" => invite.summary = truncate_chars(unescape_text(prop.value.trim()), 500),
            "LOCATION" => invite.location = truncate_chars(unescape_text(prop.value.trim()), 500),
            "DESCRIPTION" => {
                invite.description = truncate_chars(unescape_text(prop.value.trim()), 10_000)
            }
            "STATUS" => invite.status = truncate_chars(prop.value.trim().to_ascii_uppercase(), 32),
            "RRULE" => invite.rrule = Some(truncate_chars(prop.value.trim().to_string(), 1000)),
            "DTSTART" => {
                let (iso, tz, all_day) = convert_datetime(prop);
                invite.dtstart = iso;
                invite.timezone = tz;
                invite.all_day = all_day;
                invite.dtstart_raw = Some(prop.raw_line.clone());
            }
            "DTEND" => {
                let (iso, _, _) = convert_datetime(prop);
                invite.dtend = Some(iso);
                invite.dtend_raw = Some(prop.raw_line.clone());
            }
            "ORGANIZER" => {
                let email = mailto_email(&prop.value);
                if email.contains('@') && email.chars().count() <= 320 {
                    invite.organizer = Some(Contact::new(
                        truncate_chars(prop.param("CN").unwrap_or_default().trim().to_string(), 200),
                        email,
                    ));
                }
            }
            "ATTENDEE" => {
                // Cap attendees: a poison invite must not bloat the index.
                if invite.attendees.len() >= 200 {
                    continue;
                }
                let email = mailto_email(&prop.value);
                if email.contains('@') && email.chars().count() <= 320 {
                    invite.attendees.push(CalendarAttendee {
                        name: truncate_chars(
                            prop.param("CN").unwrap_or_default().trim().to_string(),
                            200,
                        ),
                        email,
                        partstat: truncate_chars(
                            prop.param("PARTSTAT")
                                .unwrap_or("NEEDS-ACTION")
                                .trim()
                                .to_ascii_uppercase(),
                            32,
                        ),
                        role: truncate_chars(
                            prop.param("ROLE")
                                .unwrap_or("REQ-PARTICIPANT")
                                .trim()
                                .to_ascii_uppercase(),
                            32,
                        ),
                    });
                }
            }
            _ => {}
        }
    }
    if invite.method.is_empty() {
        invite.method = truncate_chars(
            method_hint.unwrap_or_default().trim().to_ascii_uppercase(),
            32,
        );
    }
    // Raw DTSTART/DTEND lines are echoed in RSVPs; cap them too.
    invite.dtstart = truncate_chars(invite.dtstart, 200);
    invite.dtend = invite.dtend.map(|v| truncate_chars(v, 200));
    invite.dtstart_raw = invite.dtstart_raw.map(|v| truncate_chars(v, 500));
    invite.dtend_raw = invite.dtend_raw.map(|v| truncate_chars(v, 500));
    invite.timezone = invite.timezone.map(|v| truncate_chars(v, 100));
    if invite.uid.is_empty() && invite.summary.is_empty() && invite.dtstart.is_empty() {
        return None;
    }
    Some(invite)
}

/// Fold a content line to <= 75 octets per RFC 5545 (continuation = CRLF + space),
/// never splitting a multi-byte character.
fn fold_line(line: &str) -> String {
    let mut out = String::new();
    let mut col = 0usize;
    for ch in line.chars() {
        let len = ch.len_utf8();
        if col + len > 74 {
            out.push_str("\r\n ");
            col = 1;
        }
        out.push(ch);
        col += len;
    }
    out
}

/// Build a METHOD:REPLY iCalendar payload answering `invite` as `me`.
/// `partstat` is ACCEPTED / TENTATIVE / DECLINED.
pub fn build_rsvp_ics(invite: &CalendarInvite, me: &Contact, partstat: &str) -> String {
    let mut lines: Vec<String> = vec![
        "BEGIN:VCALENDAR".to_string(),
        "PRODID:-//WebMailA//Calendar RSVP//ZH-TW".to_string(),
        "VERSION:2.0".to_string(),
        "METHOD:REPLY".to_string(),
        "BEGIN:VEVENT".to_string(),
        format!("UID:{}", invite.uid.chars().filter(|c| !c.is_control()).collect::<String>()),
        format!("SEQUENCE:{}", invite.sequence),
        format!("DTSTAMP:{}", Utc::now().format("%Y%m%dT%H%M%SZ")),
    ];
    if let Some(raw) = &invite.dtstart_raw {
        lines.push(raw.clone());
    }
    if let Some(raw) = &invite.dtend_raw {
        lines.push(raw.clone());
    }
    if !invite.summary.is_empty() {
        lines.push(format!("SUMMARY:{}", escape_text(&invite.summary)));
    }
    if let Some(org) = &invite.organizer {
        if org.name.trim().is_empty() {
            lines.push(format!("ORGANIZER:mailto:{}", org.email));
        } else {
            lines.push(format!(
                "ORGANIZER;CN={}:mailto:{}",
                org.name.trim().chars().map(|c| if c.is_control() || matches!(c, '"' | ';' | ':' | ',') { ' ' } else { c }).collect::<String>(),
                org.email
            ));
        }
    }
    let cn: String = me.name.trim().chars().map(|c| if c.is_control() || matches!(c, '"' | ';' | ':' | ',') { ' ' } else { c }).collect();
    if cn.is_empty() {
        lines.push(format!(
            "ATTENDEE;PARTSTAT={partstat}:mailto:{}",
            me.email.trim()
        ));
    } else {
        lines.push(format!(
            "ATTENDEE;CN={cn};PARTSTAT={partstat}:mailto:{}",
            me.email.trim()
        ));
    }
    lines.push("END:VEVENT".to_string());
    lines.push("END:VCALENDAR".to_string());
    lines
        .iter()
        .map(|l| fold_line(l))
        .collect::<Vec<_>>()
        .join("\r\n")
        + "\r\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    const INVITE: &str = "BEGIN:VCALENDAR\r\n\
PRODID:-//Test//EN\r\n\
VERSION:2.0\r\n\
METHOD:REQUEST\r\n\
BEGIN:VTIMEZONE\r\n\
TZID:Asia/Taipei\r\n\
END:VTIMEZONE\r\n\
BEGIN:VEVENT\r\n\
UID:evt-123@webmaila.test\r\n\
SEQUENCE:2\r\n\
DTSTAMP:20261224T040000Z\r\n\
DTSTART;TZID=Asia/Taipei:20261225T100000\r\n\
DTEND;TZID=Asia/Taipei:20261225T110000\r\n\
SUMMARY:產品會議\\, 第一季\\; 檢討\r\n\
LOCATION:台北辦公室 3F\\, 會議室 A\r\n\
DESCRIPTION:第一行\\n第二行，這是一段很長很長的說明文字用來測試折行處理是否正確還原\r\n 延續行內容\r\n\
ORGANIZER;CN=李小華:mailto:hua.li@webmaila.test\r\n\
ATTENDEE;CN=王小明;PARTSTAT=NEEDS-ACTION;ROLE=REQ-PARTICIPANT:mailto:ming.wang@webmaila.test\r\n\
ATTENDEE;PARTSTAT=ACCEPTED;ROLE=OPT-PARTICIPANT:mailto:qiang.chen@webmaila.test\r\n\
RRULE:FREQ=WEEKLY;COUNT=4\r\n\
STATUS:CONFIRMED\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";

    #[test]
    fn parses_invite_with_tzid_and_escapes() {
        let inv = parse_calendar_invite(INVITE, Some("REQUEST")).unwrap();
        assert_eq!(inv.uid, "evt-123@webmaila.test");
        assert_eq!(inv.method, "REQUEST");
        assert_eq!(inv.sequence, 2);
        assert_eq!(inv.summary, "產品會議, 第一季; 檢討");
        assert_eq!(inv.location, "台北辦公室 3F, 會議室 A");
        assert_eq!(inv.dtstart, "2026-12-25T10:00:00");
        assert_eq!(inv.dtend.as_deref(), Some("2026-12-25T11:00:00"));
        assert_eq!(inv.timezone.as_deref(), Some("Asia/Taipei"));
        assert!(!inv.all_day);
        assert!(inv.description.contains("第一行\n第二行"));
        assert!(inv.description.contains("延續行內容"));
        let org = inv.organizer.unwrap();
        assert_eq!(org.email, "hua.li@webmaila.test");
        assert_eq!(org.name, "李小華");
        assert_eq!(inv.attendees.len(), 2);
        assert_eq!(inv.attendees[0].partstat, "NEEDS-ACTION");
        assert_eq!(inv.attendees[1].role, "OPT-PARTICIPANT");
        assert_eq!(inv.rrule.as_deref(), Some("FREQ=WEEKLY;COUNT=4"));
        assert_eq!(inv.status, "CONFIRMED");
    }

    #[test]
    fn parses_all_day_and_utc_and_cancel() {
        let ics = "BEGIN:VCALENDAR\nMETHOD:CANCEL\nBEGIN:VEVENT\nUID:evt-9\nSEQUENCE:3\nDTSTART;VALUE=DATE:20261226\nDTEND;VALUE=DATE:20261227\nSUMMARY:全天活動\nSTATUS:CANCELLED\nEND:VEVENT\nEND:VCALENDAR\n";
        let inv = parse_calendar_invite(ics, None).unwrap();
        assert_eq!(inv.method, "CANCEL");
        assert!(inv.all_day);
        assert_eq!(inv.dtstart, "2026-12-26");
        assert_eq!(inv.status, "CANCELLED");

        let ics2 = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:evt-10\nDTSTART:20261225T020000Z\nSUMMARY:UTC 會議\nEND:VEVENT\nEND:VCALENDAR\n";
        let inv2 = parse_calendar_invite(ics2, None).unwrap();
        assert_eq!(inv2.dtstart, "2026-12-25T02:00:00Z");
        assert_eq!(inv2.timezone.as_deref(), Some("UTC"));
    }

    #[test]
    fn multibyte_datetime_values_do_not_panic() {
        // VALUE=DATE with multi-byte chars filling exactly 8 bytes, and a
        // DATE-TIME whose digit slots hold multi-byte chars: both used to
        // panic slicing at non-char-boundaries. They must fall through to
        // the verbatim branch instead.
        for dtstart in [
            "DTSTART;VALUE=DATE:2026年12",   // 4 + 3 + 2 = 9 bytes, not 8
            "DTSTART;VALUE=DATE:年12月25",   // 3+2+3+2 = 10 bytes
            "DTSTART;VALUE=DATE:20261é2",    // exactly 8 bytes, é spans 5..7
            "DTSTART:20261225T100é0",        // exactly 15 bytes, é spans 12..14
            "DTSTART:2026年225T100000",      // multi-byte inside the date part
            "DTSTART:ééééééééT100000",
        ] {
            let ics = format!(
                "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:evt-x\n{dtstart}\nSUMMARY:惡意邀請\nEND:VEVENT\nEND:VCALENDAR\n"
            );
            let inv = parse_calendar_invite(&ics, None).expect(dtstart);
            assert_eq!(inv.uid, "evt-x");
            // Verbatim fallback: no fabricated ISO date.
            assert!(!inv.dtstart.contains("2026-"), "{} -> {}", dtstart, inv.dtstart);
        }
    }

    #[test]
    fn ics_method_cancel_beats_mime_hint_and_fields_are_capped() {
        let mut ics = String::from(
            "BEGIN:VCALENDAR\nMETHOD:CANCEL\nBEGIN:VEVENT\nUID:evt-cancel\nDTSTART:20261225T100000Z\n",
        );
        ics.push_str(&format!("SUMMARY:{}\n", "題".repeat(2000)));
        ics.push_str(&format!("LOCATION:{}\n", "地".repeat(2000)));
        ics.push_str(&format!("DESCRIPTION:{}\n", "說".repeat(50_000)));
        for i in 0..500 {
            ics.push_str(&format!("ATTENDEE:mailto:user{i}@example.com\n"));
        }
        ics.push_str("END:VEVENT\nEND:VCALENDAR\n");
        let inv = parse_calendar_invite(&ics, Some("REQUEST")).unwrap();
        assert_eq!(inv.method, "CANCEL");
        assert_eq!(inv.summary.chars().count(), 500);
        assert_eq!(inv.location.chars().count(), 500);
        assert_eq!(inv.description.chars().count(), 10_000);
        assert_eq!(inv.attendees.len(), 200);
    }

    #[test]
    fn rejects_non_calendar() {
        assert!(parse_calendar_invite("hello world", None).is_none());
        assert!(parse_calendar_invite("BEGIN:VCALENDAR\nEND:VCALENDAR\n", None).is_none());
    }

    #[test]
    fn rsvp_reply_round_trips() {
        let inv = parse_calendar_invite(INVITE, Some("REQUEST")).unwrap();
        let me = Contact::new("王小明", "ming.wang@webmaila.test");
        let ics = build_rsvp_ics(&inv, &me, "ACCEPTED");
        assert!(ics.contains("METHOD:REPLY"));
        assert!(ics.contains("UID:evt-123@webmaila.test"));
        assert!(ics.contains("SEQUENCE:2"));
        assert!(ics.contains("PARTSTAT=ACCEPTED"));
        assert!(ics.contains("DTSTART;TZID=Asia/Taipei:20261225T100000"));
        let back = parse_calendar_invite(&ics, Some("REPLY")).unwrap();
        assert_eq!(back.method, "REPLY");
        assert_eq!(back.attendees[0].email, "ming.wang@webmaila.test");
        assert_eq!(back.attendees[0].partstat, "ACCEPTED");
        assert_eq!(back.organizer.unwrap().email, "hua.li@webmaila.test");
    }

    #[test]
    fn valarm_description_does_not_overwrite_event_and_mailto_case() {
        let ics = "BEGIN:VCALENDAR\nMETHOD:REQUEST\nBEGIN:VEVENT\nUID:evt-alarm\nDTSTART:20261225T100000Z\nSUMMARY:會議\nDESCRIPTION:活動說明\nORGANIZER;CN=Org:MailTo:org@example.com?subject=x\nBEGIN:VALARM\nTRIGGER:-PT15M\nDESCRIPTION:提醒文字\nEND:VALARM\nEND:VEVENT\nEND:VCALENDAR\n";
        let inv = parse_calendar_invite(ics, None).unwrap();
        assert_eq!(inv.description, "活動說明");
        assert_eq!(inv.organizer.unwrap().email, "org@example.com");
    }


    #[test]
    fn invalid_datetime_is_not_fabricated_into_iso() {
        let ics = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:evt-bad\nDTSTART:20261340T256060Z\nSUMMARY:x\nEND:VEVENT\nEND:VCALENDAR\n";
        let inv = parse_calendar_invite(ics, None).unwrap();
        assert_eq!(inv.dtstart, "20261340T256060Z");
    }

}
