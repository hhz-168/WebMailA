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
            // .get(): "%a<multibyte>" would slice inside a character.
            if let Some(hex) = v.get(i + 1..i + 3) {
                if let Ok(byte) = u8::from_str_radix(hex, 16) {
                    out.push(byte);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    let decoded = String::from_utf8_lossy(&out).trim().to_string();
    // Percent-decoding must not smuggle CR/LF (or other controls /
    // structural characters) into an address that is later echoed into
    // an RSVP .ics: `org@example.com%0D%0AATTENDEE...` would otherwise
    // inject whole content lines. Such an "address" is rejected whole.
    if decoded
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '<' | '>' | '"' | ';' | ':' | ',' | '\\' | '(' | ')' | '[' | ']'))
    {
        return String::new();
    }
    decoded
}

/// Strip characters that must never appear inside an address written
/// into a generated .ics line (defense in depth for organizer/attendee
/// values that arrived via stored data rather than this parser).
fn sanitize_ics_email(email: &str) -> String {
    email
        .trim()
        .chars()
        .filter(|c| {
            !c.is_control()
                && !c.is_whitespace()
                && !matches!(c, '<' | '>' | '"' | ';' | ':' | ',' | '\\' | '(' | ')' | '[' | ']')
        })
        .collect()
}

/// Outlook/Exchange writes Windows time-zone names as TZID instead of
/// IANA names. Map the common ones so the UI can convert with Intl;
/// anything unmapped is kept verbatim and named, never guessed.
fn windows_tz_to_iana(name: &str) -> Option<&'static str> {
    Some(match name {
        "Dateline Standard Time" => "Etc/GMT+12",
        "UTC-11" => "Etc/GMT+11",
        "Aleutian Standard Time" | "Hawaiian Standard Time" => "Pacific/Honolulu",
        "Marquesas Standard Time" => "Pacific/Marquesas",
        "Alaskan Standard Time" => "America/Anchorage",
        "UTC-09" => "Etc/GMT+9",
        "Pacific Standard Time (Mexico)" => "America/Tijuana",
        "UTC-08" => "Etc/GMT+8",
        "Pacific Standard Time" => "America/Los_Angeles",
        "US Mountain Standard Time" => "America/Phoenix",
        "Mountain Standard Time (Mexico)" => "America/Mazatlan",
        "Mountain Standard Time" => "America/Denver",
        "Yukon Standard Time" => "America/Whitehorse",
        "Central America Standard Time" => "America/Guatemala",
        "Central Standard Time" => "America/Chicago",
        "Easter Island Standard Time" => "Pacific/Easter",
        "Central Standard Time (Mexico)" => "America/Mexico_City",
        "Canada Central Standard Time" => "America/Regina",
        "SA Pacific Standard Time" => "America/Bogota",
        "Eastern Standard Time (Mexico)" => "America/Cancun",
        "Eastern Standard Time" => "America/New_York",
        "Haiti Standard Time" => "America/Port-au-Prince",
        "Cuba Standard Time" => "America/Havana",
        "US Eastern Standard Time" => "America/Indiana/Indianapolis",
        "Turks And Caicos Standard Time" => "America/Grand_Turk",
        "Paraguay Standard Time" => "America/Asuncion",
        "Atlantic Standard Time" => "America/Halifax",
        "Venezuela Standard Time" => "America/Caracas",
        "Central Brazilian Standard Time" => "America/Cuiaba",
        "SA Western Standard Time" => "America/La_Paz",
        "Pacific SA Standard Time" => "America/Santiago",
        "Newfoundland Standard Time" => "America/St_Johns",
        "Tocantins Standard Time" => "America/Araguaina",
        "E. South America Standard Time" => "America/Sao_Paulo",
        "SA Eastern Standard Time" => "America/Cayenne",
        "Argentina Standard Time" => "America/Argentina/Buenos_Aires",
        "Montevideo Standard Time" => "America/Montevideo",
        "Magallanes Standard Time" => "America/Punta_Arenas",
        "Saint Pierre Standard Time" => "America/Miquelon",
        "Bahia Standard Time" => "America/Bahia",
        "UTC-02" => "Etc/GMT+2",
        "Azores Standard Time" => "Atlantic/Azores",
        "Cape Verde Standard Time" => "Atlantic/Cape_Verde",
        "UTC" | "GMT Standard Time" => "Europe/London",
        "Greenwich Standard Time" => "Atlantic/Reykjavik",
        "Sao Tome Standard Time" => "Africa/Sao_Tome",
        "Morocco Standard Time" => "Africa/Casablanca",
        "W. Europe Standard Time" => "Europe/Berlin",
        "Central Europe Standard Time" => "Europe/Budapest",
        "Romance Standard Time" => "Europe/Paris",
        "Central European Standard Time" => "Europe/Warsaw",
        "W. Central Africa Standard Time" => "Africa/Lagos",
        "Jordan Standard Time" => "Asia/Amman",
        "GTB Standard Time" => "Europe/Bucharest",
        "Middle East Standard Time" => "Asia/Beirut",
        "Egypt Standard Time" => "Africa/Cairo",
        "E. Europe Standard Time" => "Europe/Chisinau",
        "Syria Standard Time" => "Asia/Damascus",
        "West Bank Standard Time" => "Asia/Hebron",
        "South Africa Standard Time" => "Africa/Johannesburg",
        "FLE Standard Time" => "Europe/Kyiv",
        "Israel Standard Time" => "Asia/Jerusalem",
        "South Sudan Standard Time" => "Africa/Juba",
        "Kaliningrad Standard Time" => "Europe/Kaliningrad",
        "Sudan Standard Time" => "Africa/Khartoum",
        "Libya Standard Time" => "Africa/Tripoli",
        "Namibia Standard Time" => "Africa/Windhoek",
        "Arabic Standard Time" => "Asia/Baghdad",
        "Turkey Standard Time" => "Europe/Istanbul",
        "Arab Standard Time" => "Asia/Riyadh",
        "Belarus Standard Time" => "Europe/Minsk",
        "Russian Standard Time" => "Europe/Moscow",
        "E. Africa Standard Time" => "Africa/Nairobi",
        "Iran Standard Time" => "Asia/Tehran",
        "Arabian Standard Time" => "Asia/Dubai",
        "Astrakhan Standard Time" => "Europe/Astrakhan",
        "Azerbaijan Standard Time" => "Asia/Baku",
        "Russia Time Zone 3" => "Europe/Samara",
        "Mauritius Standard Time" => "Indian/Mauritius",
        "Saratov Standard Time" => "Europe/Saratov",
        "Georgian Standard Time" => "Asia/Tbilisi",
        "Volgograd Standard Time" => "Europe/Volgograd",
        "Caucasus Standard Time" => "Asia/Yerevan",
        "Afghanistan Standard Time" => "Asia/Kabul",
        "West Asia Standard Time" => "Asia/Tashkent",
        "Ekaterinburg Standard Time" => "Asia/Yekaterinburg",
        "Pakistan Standard Time" => "Asia/Karachi",
        "Qyzylorda Standard Time" => "Asia/Qyzylorda",
        "India Standard Time" => "Asia/Kolkata",
        "Sri Lanka Standard Time" => "Asia/Colombo",
        "Nepal Standard Time" => "Asia/Kathmandu",
        "Central Asia Standard Time" => "Asia/Almaty",
        "Bangladesh Standard Time" => "Asia/Dhaka",
        "Omsk Standard Time" => "Asia/Omsk",
        "Myanmar Standard Time" => "Asia/Yangon",
        "SE Asia Standard Time" => "Asia/Bangkok",
        "Altai Standard Time" => "Asia/Barnaul",
        "W. Mongolia Standard Time" => "Asia/Hovd",
        "North Asia Standard Time" => "Asia/Krasnoyarsk",
        "N. Central Asia Standard Time" => "Asia/Novosibirsk",
        "Tomsk Standard Time" => "Asia/Tomsk",
        "China Standard Time" => "Asia/Shanghai",
        "North Asia East Standard Time" => "Asia/Irkutsk",
        "Singapore Standard Time" => "Asia/Singapore",
        "W. Australia Standard Time" => "Australia/Perth",
        "Taipei Standard Time" => "Asia/Taipei",
        "Ulaanbaatar Standard Time" => "Asia/Ulaanbaatar",
        "Aus Central W. Standard Time" => "Australia/Eucla",
        "Transbaikal Standard Time" => "Asia/Chita",
        "Tokyo Standard Time" => "Asia/Tokyo",
        "North Korea Standard Time" => "Asia/Pyongyang",
        "Korea Standard Time" => "Asia/Seoul",
        "Yakutsk Standard Time" => "Asia/Yakutsk",
        "Cen. Australia Standard Time" => "Australia/Adelaide",
        "AUS Central Standard Time" => "Australia/Darwin",
        "E. Australia Standard Time" => "Australia/Brisbane",
        "AUS Eastern Standard Time" => "Australia/Sydney",
        "West Pacific Standard Time" => "Pacific/Port_Moresby",
        "Tasmania Standard Time" => "Australia/Hobart",
        "Vladivostok Standard Time" => "Asia/Vladivostok",
        "Lord Howe Standard Time" => "Australia/Lord_Howe",
        "Bougainville Standard Time" => "Pacific/Bougainville",
        "Russia Time Zone 10" => "Asia/Srednekolymsk",
        "Magadan Standard Time" => "Asia/Magadan",
        "Norfolk Standard Time" => "Pacific/Norfolk",
        "Sakhalin Standard Time" => "Asia/Sakhalin",
        "Central Pacific Standard Time" => "Pacific/Guadalcanal",
        "Russia Time Zone 11" => "Asia/Kamchatka",
        "New Zealand Standard Time" => "Pacific/Auckland",
        "UTC+12" => "Etc/GMT-12",
        "Fiji Standard Time" => "Pacific/Fiji",
        "Chatham Islands Standard Time" => "Pacific/Chatham",
        "UTC+13" => "Etc/GMT-13",
        "Tonga Standard Time" => "Pacific/Tongatapu",
        "Samoa Standard Time" => "Pacific/Apia",
        "Line Islands Standard Time" => "Pacific/Kiritimati",
        _ => return None,
    })
}

/// Normalise a TZID for storage: strip a leading `/` (some generators),
/// map Windows names to IANA, and resolve a custom TZID through its
/// VTIMEZONE fixed offset (`UTC+09:00`) when the payload declares one.
/// Unrecognised names pass through verbatim.
fn normalize_tzid(raw: &str, vtimezone_offsets: &[(String, String)]) -> String {
    let name = raw.trim().trim_matches('"').trim_start_matches('/').trim();
    if let Some(iana) = windows_tz_to_iana(name) {
        return iana.to_string();
    }
    if name.contains('/') || name == "UTC" {
        return name.to_string();
    }
    if let Some((_, offset)) = vtimezone_offsets.iter().find(|(tzid, _)| tzid == name) {
        return offset.clone();
    }
    name.to_string()
}

/// Extract `TZID -> UTC±HH:MM` from VTIMEZONE components (STANDARD
/// offset preferred; DST transition rules are not evaluated, so this
/// is a fixed-offset approximation used only for custom TZIDs that
/// have no IANA name).
fn vtimezone_offsets(props: &[IcsProperty]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut current_tzid: Option<String> = None;
    let mut in_vtimezone = false;
    let mut component = String::new();
    let mut standard: Option<String> = None;
    let mut daylight: Option<String> = None;
    let format_offset = |value: &str| -> Option<String> {
        let v = value.trim();
        let (sign, rest) = match v.strip_prefix('-') {
            Some(rest) => ('-', rest),
            None => ('+', v.strip_prefix('+').unwrap_or(v)),
        };
        if rest.len() >= 4 && rest.bytes().take(4).all(|b| b.is_ascii_digit()) {
            Some(format!("UTC{sign}{}:{}", &rest[0..2], &rest[2..4]))
        } else {
            None
        }
    };
    for prop in props {
        match prop.name.as_str() {
            "BEGIN" if prop.value.eq_ignore_ascii_case("VTIMEZONE") => {
                in_vtimezone = true;
                current_tzid = None;
                standard = None;
                daylight = None;
            }
            "END" if prop.value.eq_ignore_ascii_case("VTIMEZONE") && in_vtimezone => {
                if let Some(tzid) = current_tzid.take() {
                    if let Some(offset) = standard.take().or_else(|| daylight.take()) {
                        out.push((tzid, offset));
                    }
                }
                in_vtimezone = false;
            }
            "BEGIN" if in_vtimezone => component = prop.value.trim().to_ascii_uppercase(),
            "TZID" if in_vtimezone && component.is_empty() => {
                current_tzid = Some(prop.value.trim().trim_matches('"').to_string());
            }
            "TZOFFSETTO" if in_vtimezone => {
                if let Some(offset) = format_offset(&prop.value) {
                    if component == "DAYLIGHT" {
                        daylight = Some(offset);
                    } else {
                        standard = Some(offset);
                    }
                }
            }
            "END" if in_vtimezone => component.clear(),
            _ => {}
        }
    }
    out
}

/// Convert an iCalendar DATE / DATE-TIME value into the stored ISO form.
/// Returns (iso, timezone, all_day). The timezone is normalised
/// (Windows TZID -> IANA, custom TZID -> its VTIMEZONE fixed offset);
/// unrecognised names are kept verbatim.
fn convert_datetime(
    prop: &IcsProperty,
    vtimezone_offsets: &[(String, String)],
) -> (String, Option<String>, bool) {
    let value = prop.value.trim();
    let tzid = prop
        .param("TZID")
        .map(|s| normalize_tzid(s, vtimezone_offsets));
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
    // DATE-TIME: YYYYMMDDTHHMMSS[Z]. Some generators emit a
    // lowercase t/z, omit seconds, or add fractional seconds;
    // those used to fall through verbatim and the card showed the
    // raw string instead of a converted time.
    let (core, utc) = match value.strip_suffix(['Z', 'z']) {
        Some(rest) => (rest, true),
        None => (value, false),
    };
    let core = core.split('.').next().unwrap_or(core);
    let core_owned;
    let core = if core.len() == 13 {
        core_owned = format!("{core}00");
        core_owned.as_str()
    } else {
        core
    };
    if core.len() == 15
        && matches!(core.as_bytes().get(8), Some(b'T') | Some(b't'))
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

/// Parse an iCalendar DURATION (`P1W`, `P3D`, `PT1H30M`, `P1DT2H`)
/// into seconds. None for malformed/oversized values.
fn parse_duration_secs(value: &str) -> Option<i64> {
    let v = value.trim().to_ascii_uppercase();
    let (sign, v) = match v.strip_prefix('-') {
        Some(rest) => (-1i64, rest),
        None => (1i64, v.strip_prefix('+').unwrap_or(&v)),
    };
    let v = v.strip_prefix('P')?;
    if let Some(weeks) = v.strip_suffix('W') {
        let w: i64 = weeks.parse().ok()?;
        return (w <= 520).then_some(sign * w * 7 * 86_400);
    }
    let (date_part, time_part) = match v.split_once('T') {
        Some((d, t)) => (d, t),
        None => (v, ""),
    };
    let mut total: i64 = 0;
    let mut seen = false;
    let scan = |part: &str, units: &[(char, i64)], total: &mut i64, seen: &mut bool| -> Option<()> {
        let mut num = String::new();
        for ch in part.chars() {
            if ch.is_ascii_digit() {
                num.push(ch);
            } else {
                let mult = units.iter().find(|(u, _)| *u == ch).map(|(_, m)| *m)?;
                let n: i64 = num.parse().ok()?;
                if n > 100_000 {
                    return None;
                }
                *total += n * mult;
                *seen = true;
                num.clear();
            }
        }
        if num.is_empty() { Some(()) } else { None }
    };
    scan(date_part, &[('D', 86_400)], &mut total, &mut seen)?;
    scan(time_part, &[('H', 3600), ('M', 60), ('S', 1)], &mut total, &mut seen)?;
    seen.then_some(sign * total)
}

/// DTEND from DTSTART + DURATION, in the same stored ISO form
/// (all-day stays a date; UTC keeps its Z; naive keeps its zone).
fn dtend_from_duration(invite: &CalendarInvite, secs: i64) -> Option<String> {
    if invite.all_day {
        let start = chrono::NaiveDate::parse_from_str(&invite.dtstart, "%Y-%m-%d").ok()?;
        let days = secs.div_euclid(86_400);
        return Some((start + chrono::Duration::days(days)).format("%Y-%m-%d").to_string());
    }
    let (naive, utc) = match invite.dtstart.strip_suffix('Z') {
        Some(rest) => (rest, true),
        None => (invite.dtstart.as_str(), false),
    };
    let start = chrono::NaiveDateTime::parse_from_str(naive, "%Y-%m-%dT%H:%M:%S").ok()?;
    let end = start + chrono::Duration::seconds(secs);
    Some(format!("{}{}", end.format("%Y-%m-%dT%H:%M:%S"), if utc { "Z" } else { "" }))
}

/// Strip tags/entities from an X-ALT-DESC text/html value.
fn strip_html_text(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut in_tag = false;
    for ch in value.chars() {
        match ch {
            '<' => {
                in_tag = true;
                out.push(' ');
            }
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    let out = out
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&");
    out.split_whitespace().collect::<Vec<_>>().join(" ")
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
        dtend_timezone: None,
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
    let tz_offsets = vtimezone_offsets(&props);
    let mut duration_secs: Option<i64> = None;
    let mut alt_description = String::new();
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
            "DURATION" => duration_secs = parse_duration_secs(&prop.value),
            "X-ALT-DESC" => {
                // Outlook sends the rich description only here when
                // DESCRIPTION is absent; dropping it lost the body.
                if alt_description.is_empty() {
                    alt_description = truncate_chars(
                        strip_html_text(&unescape_text(prop.value.trim())),
                        10_000,
                    );
                }
            }
            "DTSTART" => {
                let (iso, tz, all_day) = convert_datetime(prop, &tz_offsets);
                invite.dtstart = iso;
                invite.timezone = tz;
                invite.all_day = all_day;
                invite.dtstart_raw = Some(prop.raw_line.clone());
            }
            "DTEND" => {
                // DTEND may carry a different TZID than DTSTART; keep
                // its own zone or the end instant is silently wrong.
                let (iso, tz, _) = convert_datetime(prop, &tz_offsets);
                invite.dtend = Some(iso);
                invite.dtend_timezone = tz;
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
    if invite.description.is_empty() && !alt_description.is_empty() {
        invite.description = alt_description;
    }
    // DURATION instead of DTEND (RFC 5545 allows either): without
    // this the card showed a start with no end at all.
    if invite.dtend.is_none() {
        if let Some(secs) = duration_secs {
            if let Some(end) = dtend_from_duration(&invite, secs) {
                invite.dtend = Some(end);
                invite.dtend_timezone = invite.timezone.clone();
            }
        }
    }
    // Raw DTSTART/DTEND lines are echoed in RSVPs; cap them too.
    invite.dtstart = truncate_chars(invite.dtstart, 200);
    invite.dtend = invite.dtend.map(|v| truncate_chars(v, 200));
    invite.dtstart_raw = invite.dtstart_raw.map(|v| truncate_chars(v, 500));
    invite.dtend_raw = invite.dtend_raw.map(|v| truncate_chars(v, 500));
    invite.timezone = invite.timezone.map(|v| truncate_chars(v, 100));
    invite.dtend_timezone = invite.dtend_timezone.map(|v| truncate_chars(v, 100));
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
    // Raw DTSTART/DTEND lines are echoed verbatim (the organizer's
    // zone/form must round-trip), but never let a stored value smuggle
    // extra content lines into the reply.
    let single_line = |raw: &str| raw.chars().filter(|c| *c != '\r' && *c != '\n').collect::<String>();
    if let Some(raw) = &invite.dtstart_raw {
        lines.push(single_line(raw));
    }
    if let Some(raw) = &invite.dtend_raw {
        lines.push(single_line(raw));
    }
    if !invite.summary.is_empty() {
        lines.push(format!("SUMMARY:{}", escape_text(&invite.summary)));
    }
    if let Some(org) = &invite.organizer {
        if org.name.trim().is_empty() {
            lines.push(format!("ORGANIZER:mailto:{}", sanitize_ics_email(&org.email)));
        } else {
            lines.push(format!(
                "ORGANIZER;CN={}:mailto:{}",
                org.name.trim().chars().map(|c| if c.is_control() || matches!(c, '"' | ';' | ':' | ',') { ' ' } else { c }).collect::<String>(),
                sanitize_ics_email(&org.email)
            ));
        }
    }
    let cn: String = me.name.trim().chars().map(|c| if c.is_control() || matches!(c, '"' | ';' | ':' | ',') { ' ' } else { c }).collect();
    if cn.is_empty() {
        lines.push(format!(
            "ATTENDEE;PARTSTAT={partstat}:mailto:{}",
            sanitize_ics_email(&me.email)
        ));
    } else {
        lines.push(format!(
            "ATTENDEE;CN={cn};PARTSTAT={partstat}:mailto:{}",
            sanitize_ics_email(&me.email)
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
    fn mailto_percent_decode_multibyte_does_not_panic() {
        // "%a<multibyte>" used to slice inside the character.
        for value in ["mailto:%a\u{e9}@example.com", "mailto:%\u{4e2d}x@example.com", "%zz@example.com"] {
            let _ = mailto_email(value);
        }
        assert_eq!(mailto_email("mailto:a%40example.com"), "a@example.com");
    }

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


    #[test]
    fn dtend_keeps_its_own_timezone() {
        let ics = "BEGIN:VCALENDAR\nMETHOD:REQUEST\nBEGIN:VEVENT\nUID:u1\nDTSTART;TZID=America/New_York:20270115T100000\nDTEND;TZID=Asia/Taipei:20270116T000000\nSUMMARY:x\nEND:VEVENT\nEND:VCALENDAR\n";
        let inv = parse_calendar_invite(ics, None).unwrap();
        assert_eq!(inv.timezone.as_deref(), Some("America/New_York"));
        assert_eq!(inv.dtend_timezone.as_deref(), Some("Asia/Taipei"));
        assert_eq!(inv.dtend.as_deref(), Some("2027-01-16T00:00:00"));
        // RSVP still echoes the original lines verbatim.
        let me = Contact::new("Ming", "ming@example.com");
        let rsvp = build_rsvp_ics(&inv, &me, "ACCEPTED");
        assert!(rsvp.contains("DTSTART;TZID=America/New_York:20270115T100000"));
        assert!(rsvp.contains("DTEND;TZID=Asia/Taipei:20270116T000000"));
    }

    #[test]
    fn windows_tzid_maps_to_iana_and_custom_tzid_uses_vtimezone_offset() {
        let ics = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:u2\nDTSTART;TZID=Eastern Standard Time:20270115T100000\nDTEND;TZID=Eastern Standard Time:20270115T110000\nSUMMARY:x\nEND:VEVENT\nEND:VCALENDAR\n";
        let inv = parse_calendar_invite(ics, None).unwrap();
        assert_eq!(inv.timezone.as_deref(), Some("America/New_York"));
        assert_eq!(inv.dtend_timezone.as_deref(), Some("America/New_York"));

        let ics = "BEGIN:VCALENDAR\nBEGIN:VTIMEZONE\nTZID:Customized Time Zone\nBEGIN:STANDARD\nDTSTART:16011104T020000\nTZOFFSETFROM:+0900\nTZOFFSETTO:+0900\nEND:STANDARD\nEND:VTIMEZONE\nBEGIN:VEVENT\nUID:u3\nDTSTART;TZID=Customized Time Zone:20270115T100000\nSUMMARY:x\nEND:VEVENT\nEND:VCALENDAR\n";
        let inv = parse_calendar_invite(ics, None).unwrap();
        assert_eq!(inv.timezone.as_deref(), Some("UTC+09:00"));

        // Unrecognised TZID with no VTIMEZONE: kept verbatim so the UI
        // can name it instead of pretending to convert.
        let ics = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:u4\nDTSTART;TZID=Mars/Olympus:20270115T100000\nSUMMARY:x\nEND:VEVENT\nEND:VCALENDAR\n";
        let inv = parse_calendar_invite(ics, None).unwrap();
        assert_eq!(inv.timezone.as_deref(), Some("Mars/Olympus"));
    }

    #[test]
    fn organizer_percent_encoded_crlf_cannot_inject_rsvp_lines() {
        let ics = "BEGIN:VCALENDAR\nMETHOD:REQUEST\nBEGIN:VEVENT\nUID:u5\nDTSTART:20270115T100000Z\nSUMMARY:meet\nORGANIZER:mailto:org@example.com%0D%0AATTENDEE;PARTSTAT=ACCEPTED:mailto:victim@example.com%0D%0AX-INJECTED:yes\nATTENDEE:mailto:ming@example.com\nEND:VEVENT\nEND:VCALENDAR\n";
        let inv = parse_calendar_invite(ics, None).unwrap();
        assert!(inv.organizer.is_none(), "control-char address must be rejected: {:?}", inv.organizer);
        let me = Contact::new("Ming", "ming@example.com");
        let rsvp = build_rsvp_ics(&inv, &me, "ACCEPTED");
        assert!(!rsvp.lines().any(|l| l.starts_with("X-INJECTED")));
        assert!(!rsvp.contains("victim@example.com"));
    }

    #[test]
    fn rsvp_ics_sanitizes_stored_email_fields() {
        // Even if a stored invite somehow carries a poisoned organizer
        // address, the generated .ics must stay single-line per field.
        let mut inv = parse_calendar_invite(INVITE, Some("REQUEST")).unwrap();
        inv.organizer = Some(Contact::new(
            "Org",
            "org@example.com\r\nATTENDEE;PARTSTAT=ACCEPTED:mailto:victim@example.com",
        ));
        let me = Contact::new("Ming", "ming@example.com");
        let rsvp = build_rsvp_ics(&inv, &me, "ACCEPTED");
        assert!(
            !rsvp.lines().any(|l| l.starts_with("ATTENDEE;PARTSTAT=ACCEPTED:mailto:victim")),
            "{rsvp}"
        );
    }

    #[test]
    fn probe_slice_c_duration_and_shapes() {
        // DURATION instead of DTEND: end must not vanish.
        let ics = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:u-dur\nDTSTART;TZID=Asia/Taipei:20261225T100000\nDURATION:PT1H30M\nSUMMARY:會議\nEND:VEVENT\nEND:VCALENDAR\n";
        let inv = parse_calendar_invite(ics, None).unwrap();
        assert_eq!(inv.dtend.as_deref(), Some("2026-12-25T11:30:00"), "duration dtend");
        assert_eq!(inv.dtend_timezone.as_deref(), Some("Asia/Taipei"));
        let ics = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:u-dur2\nDTSTART;VALUE=DATE:20261225\nDURATION:P3D\nSUMMARY:全天\nEND:VEVENT\nEND:VCALENDAR\n";
        let inv = parse_calendar_invite(ics, None).unwrap();
        assert_eq!(inv.dtend.as_deref(), Some("2026-12-28"), "all-day duration");
        // lowercase t/z and missing seconds are emitted by some generators.
        let ics = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:u-lc\nDTSTART:20261225t100000z\nDTEND:20261225T1100Z\nSUMMARY:x\nEND:VEVENT\nEND:VCALENDAR\n";
        let inv = parse_calendar_invite(ics, None).unwrap();
        assert_eq!(inv.dtstart, "2026-12-25T10:00:00Z");
        assert_eq!(inv.dtend.as_deref(), Some("2026-12-25T11:00:00Z"));
        // X-ALT-DESC html description fallback when no DESCRIPTION.
        let ics = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:u-alt\nDTSTART:20261225T100000Z\nSUMMARY:x\nX-ALT-DESC;FMTTYPE=text/html:<p>會議說明內容</p>\nEND:VEVENT\nEND:VCALENDAR\n";
        let inv = parse_calendar_invite(ics, None).unwrap();
        assert!(inv.description.contains("會議說明內容"), "x-alt-desc: {}", inv.description);
    }

}
