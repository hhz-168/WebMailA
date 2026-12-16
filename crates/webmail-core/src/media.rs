//! Deterministic, self-contained SVG artwork for demo mail covers, inline images and
//! attachments. Everything is generated locally so the UI never depends on an image CDN.

pub const MEDIA_KEYS: &[&str] = &[
    "kyoto", "coast", "brand", "design", "coffee", "paper", "interior", "product", "chart",
    "night", "garden", "alpine", "sale", "abstract", "map", "studio",
];

fn escape_xml(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Resolve an arbitrary key to one of the curated scenes.
fn scene_name(key: &str) -> &'static str {
    let k = key.trim().to_ascii_lowercase();
    if let Some(hit) = MEDIA_KEYS.iter().find(|m| **m == k) {
        return hit;
    }
    // Stable hash for unknown keys so new labels still get pleasant artwork.
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in k.bytes() {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    MEDIA_KEYS[(hash as usize) % 14]
}

/// Render an SVG scene. Width/height are clamped and used as the intrinsic size while the
/// drawing itself lives in a 800×500 coordinate system with slice scaling.
pub fn render_media(key: &str, width: Option<u32>, height: Option<u32>) -> String {
    let w = width.unwrap_or(800).clamp(64, 2400);
    let h = height.unwrap_or_else(|| ((w as f32) * 5.0 / 8.0).round() as u32).clamp(64, 2400);
    let name = scene_name(key);
    let scene = match name {
        "kyoto" => KYOTO,
        "coast" => COAST,
        "brand" => BRAND,
        "design" => DESIGN,
        "coffee" => COFFEE,
        "paper" => PAPER,
        "interior" => INTERIOR,
        "product" => PRODUCT,
        "chart" => CHART,
        "night" => NIGHT,
        "garden" => GARDEN,
        "alpine" => ALPINE,
        "sale" => SALE,
        "map" => MAP,
        "studio" => STUDIO,
        _ => ABSTRACT,
    };
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 800 500" width="{w}" height="{h}" preserveAspectRatio="xMidYMid slice" role="img" aria-label="WebMailA illustration {name}"><title>{title}</title>{scene}<filter id="wm-grain" x="0" y="0" width="100%" height="100%"><feTurbulence type="fractalNoise" baseFrequency="0.82" numOctaves="2" stitchTiles="stitch"/><feColorMatrix type="saturate" values="0"/></filter><rect width="800" height="500" filter="url(#wm-grain)" opacity="0.085" style="mix-blend-mode:multiply"/></svg>"##,
        name = name,
        title = escape_xml(name),
    )
}

const KYOTO: &str = r##"
<defs>
  <linearGradient id="ky-sky" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#F8DCC0"/><stop offset="0.52" stop-color="#F2B38C"/><stop offset="1" stop-color="#DF806C"/></linearGradient>
  <linearGradient id="ky-water" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#B25D56"/><stop offset="1" stop-color="#3E2B3E"/></linearGradient>
  <linearGradient id="ky-torii" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#2A1C25"/><stop offset="1" stop-color="#150F18"/></linearGradient>
</defs>
<rect width="800" height="500" fill="url(#ky-sky)"/>
<circle cx="585" cy="168" r="150" fill="#FFE6C2" opacity="0.28"/>
<circle cx="585" cy="168" r="96" fill="#FFF4DF" opacity="0.96"/>
<path d="M80 110 q10 -12 20 0 q10 -12 20 0" fill="none" stroke="#5A3540" stroke-width="2.4" stroke-linecap="round" opacity="0.65"/>
<path d="M132 82 q8 -10 16 0 q8 -10 16 0" fill="none" stroke="#5A3540" stroke-width="2" stroke-linecap="round" opacity="0.55"/>
<path d="M0 300 L90 240 L170 286 L250 226 L340 290 L430 246 L520 300 L620 254 L720 302 L800 262 L800 360 L0 360 Z" fill="#A55F60" opacity="0.62"/>
<path d="M0 330 L110 280 L210 322 L310 270 L420 328 L540 282 L650 330 L760 288 L800 312 L800 360 L0 360 Z" fill="#7B4652" opacity="0.85"/>
<rect y="348" width="800" height="152" fill="url(#ky-water)"/>
<g opacity="0.55">
  <rect x="250" y="368" width="450" height="3" rx="1.5" fill="#FFD9B0"/><rect x="320" y="384" width="380" height="3" rx="1.5" fill="#FFD9B0"/>
  <rect x="400" y="402" width="300" height="3" rx="1.5" fill="#FFD9B0"/><rect x="470" y="424" width="200" height="2.6" rx="1.3" fill="#FFD9B0"/>
</g>
<g opacity="0.28" transform="translate(0 690) scale(1 -1)">
  <rect x="252" y="180" width="34" height="230" fill="#1A121C"/><rect x="392" y="180" width="34" height="230" fill="#1A121C"/>
  <path d="M208 182 Q339 150 470 182 L470 204 Q339 176 208 204 Z" fill="#1A121C"/>
  <rect x="238" y="228" width="202" height="20" rx="4" fill="#1A121C"/>
</g>
<g>
  <rect x="252" y="190" width="36" height="196" rx="4" fill="url(#ky-torii)"/>
  <rect x="392" y="190" width="36" height="196" rx="4" fill="url(#ky-torii)"/>
  <path d="M204 176 Q340 142 476 176 L476 200 Q340 170 204 200 Z" fill="url(#ky-torii)"/>
  <rect x="226" y="166" width="228" height="16" rx="5" fill="#171019"/>
  <rect x="238" y="224" width="204" height="22" rx="4" fill="url(#ky-torii)"/>
  <rect x="326" y="196" width="28" height="34" rx="3" fill="#1B131D"/>
  <rect x="240" y="380" width="60" height="14" rx="4" fill="#130E16"/>
  <rect x="380" y="380" width="60" height="14" rx="4" fill="#130E16"/>
  <path d="M330 223 h20 v18 q0 8 -10 8 q-10 0 -10 -8 z" fill="#C0553A" opacity="0.85"/>
</g>
<g fill="#241A24">
  <path d="M64 404 L92 300 L120 404 Z"/><path d="M46 360 L92 268 L138 360 Z"/><path d="M58 322 L92 250 L126 322 Z"/><rect x="88" y="398" width="8" height="42"/>
  <path d="M-6 426 L30 320 L66 426 Z"/><path d="M-22 382 L30 286 L82 382 Z"/><rect x="26" y="420" width="8" height="40"/>
</g>
<g fill="#1A1220" opacity="0.9">
  <path d="M690 438 L724 332 L758 438 Z"/><path d="M670 392 L724 296 L778 392 Z"/><rect x="720" y="432" width="8" height="34"/>
</g>
"##;

const COAST: &str = r##"
<defs>
  <linearGradient id="co-sky" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#B9E0DF"/><stop offset="0.6" stop-color="#F1E6D3"/><stop offset="1" stop-color="#F8DDBE"/></linearGradient>
  <linearGradient id="co-sea" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#69B3AD"/><stop offset="0.5" stop-color="#3B8A8B"/><stop offset="1" stop-color="#1C5662"/></linearGradient>
</defs>
<rect width="800" height="500" fill="url(#co-sky)"/>
<circle cx="612" cy="142" r="120" fill="#FFE9C5" opacity="0.35"/>
<circle cx="612" cy="142" r="68" fill="#FFF7E8"/>
<g fill="#FFFFFF" opacity="0.8">
  <ellipse cx="150" cy="126" rx="82" ry="20"/><ellipse cx="202" cy="108" rx="52" ry="20"/><ellipse cx="112" cy="112" rx="40" ry="16"/>
  <ellipse cx="392" cy="190" rx="64" ry="14" opacity="0.65"/><ellipse cx="440" cy="178" rx="38" ry="13" opacity="0.65"/>
</g>
<path d="M60 246 q10 -12 20 0 q10 -12 20 0" fill="none" stroke="#326A70" stroke-width="2.6" stroke-linecap="round" opacity="0.7"/>
<path d="M118 224 q8 -10 16 0 q8 -10 16 0" fill="none" stroke="#326A70" stroke-width="2.2" stroke-linecap="round" opacity="0.6"/>
<path d="M0 318 Q120 290 240 318 T480 318 T720 318 T960 318 L960 500 L0 500 Z" fill="#7CC0B8" opacity="0.7"/>
<path d="M0 338 Q140 306 280 338 T560 338 T840 338 L840 500 L0 500 Z" fill="#55A3A1" opacity="0.85"/>
<rect y="350" width="800" height="150" fill="url(#co-sea)"/>
<path d="M0 380 Q100 356 200 380 T400 380 T600 380 T800 380" fill="none" stroke="#BFE6E0" stroke-width="4" stroke-linecap="round" opacity="0.7"/>
<path d="M40 422 Q140 400 240 422 T440 422 T640 422 T840 422" fill="none" stroke="#BFE6E0" stroke-width="3" stroke-linecap="round" opacity="0.45"/>
<g>
  <path d="M512 322 L512 228 L584 306 Z" fill="#FFFDF7"/>
  <path d="M500 322 L500 252 L448 310 Z" fill="#F6E7D2"/>
  <path d="M432 322 L596 322 L574 344 L454 344 Z" fill="#F26B3A"/>
  <rect x="507" y="222" width="4" height="100" fill="#1E3B40"/>
  <path d="M432 344 q82 10 164 0 l-12 10 q-70 8 -140 0 z" fill="#1E3B40" opacity="0.25"/>
</g>
<path d="M0 462 Q70 438 150 470 Q240 500 320 470 L320 500 L0 500 Z" fill="#F4E6CF"/>
<path d="M650 500 Q730 458 800 468 L800 500 Z" fill="#F4E6CF"/>
<g fill="#1D5660" opacity="0.8">
  <path d="M664 420 q4 -30 10 0 q8 -24 14 0 q10 -32 18 0 l-2 22 h-42 z"/>
  <path d="M718 436 q4 -24 8 0 q7 -20 12 0 q8 -24 14 0 l-2 16 h-34 z" opacity="0.75"/>
</g>
"##;

const BRAND: &str = r##"
<defs>
  <linearGradient id="br-bg" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#F8F4EB"/><stop offset="1" stop-color="#E9E1D2"/></linearGradient>
  <linearGradient id="br-green" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#256B55"/><stop offset="1" stop-color="#143F33"/></linearGradient>
</defs>
<rect width="800" height="500" fill="url(#br-bg)"/>
<circle cx="688" cy="88" r="52" fill="none" stroke="#132019" stroke-width="2" opacity="0.3"/>
<rect x="64" y="84" width="280" height="332" rx="78" fill="url(#br-green)"/>
<path d="M290 84 h54 v180 q0 78 -78 78 h-52 q76 -18 76 -140 z" fill="#2F7A63" opacity="0.55"/>
<circle cx="516" cy="206" r="112" fill="#F26B3A"/>
<path d="M404 206 a112 112 0 0 0 224 0 z" fill="#D95529" opacity="0.35"/>
<circle cx="516" cy="206" r="58" fill="#F8F4EB" opacity="0.92"/>
<circle cx="516" cy="206" r="22" fill="#1E5B48"/>
<path d="M150 416 h500" stroke="#132019" stroke-width="2" opacity="0.35"/>
<g fill="#132019">
  <rect x="150" y="140" width="76" height="12" rx="6"/><rect x="150" y="164" width="44" height="12" rx="6" opacity="0.7"/>
</g>
<g fill="#F8F4EB" opacity="0.85">
  <circle cx="164" cy="330" r="14"/><circle cx="202" cy="330" r="14"/><circle cx="240" cy="330" r="14" opacity="0.5"/><circle cx="278" cy="330" r="14" opacity="0.5"/>
</g>
<rect x="628" y="328" width="84" height="84" rx="24" fill="#132019" transform="rotate(12 670 370)"/>
<circle cx="670" cy="370" r="14" fill="#F26B3A"/>
<path d="M612 118 q44 -38 92 4" fill="none" stroke="#F26B3A" stroke-width="5" stroke-linecap="round" opacity="0.85"/>
<g fill="#132019" opacity="0.16">
  <circle cx="600" cy="404" r="4"/><circle cx="620" cy="404" r="4"/><circle cx="640" cy="404" r="4"/><circle cx="660" cy="404" r="4"/><circle cx="680" cy="404" r="4"/><circle cx="700" cy="404" r="4"/>
  <circle cx="600" cy="424" r="4"/><circle cx="620" cy="424" r="4"/><circle cx="640" cy="424" r="4"/><circle cx="660" cy="424" r="4"/><circle cx="680" cy="424" r="4"/><circle cx="700" cy="424" r="4"/>
</g>
"##;

const DESIGN: &str = r##"
<defs>
  <pattern id="de-grid" width="40" height="40" patternUnits="userSpaceOnUse"><path d="M40 0 H0 V40" fill="none" stroke="#CFC5B4" stroke-width="1"/></pattern>
  <pattern id="de-dots" width="18" height="18" patternUnits="userSpaceOnUse"><circle cx="4" cy="4" r="3" fill="#132019"/></pattern>
  <pattern id="de-stripes" width="16" height="16" patternUnits="userSpaceOnUse" patternTransform="rotate(35)"><rect width="8" height="16" fill="#F26B3A"/></pattern>
</defs>
<rect width="800" height="500" fill="#F1EBDF"/>
<rect width="800" height="500" fill="url(#de-grid)"/>
<path d="M96 430 V192 a128 128 0 0 1 256 0 V430 Z" fill="#1E5B48"/>
<path d="M160 430 V210 a64 64 0 0 1 128 0 V430 Z" fill="#F1EBDF"/>
<path d="M160 430 V210 a64 64 0 0 1 128 0 V430 Z" fill="url(#de-dots)" opacity="0.16"/>
<path d="M430 430 a190 190 0 0 1 190 -190 V430 Z" fill="#F26B3A"/>
<circle cx="668" cy="166" r="84" fill="none" stroke="#132019" stroke-width="3"/>
<circle cx="668" cy="166" r="34" fill="#132019"/>
<rect x="524" y="70" width="92" height="92" rx="24" fill="url(#de-stripes)"/>
<path d="M510 430 h210" stroke="#132019" stroke-width="3"/>
<g fill="#132019">
  <circle cx="530" cy="372" r="7"/><circle cx="558" cy="372" r="7"/><circle cx="586" cy="372" r="7"/>
</g>
<g fill="#F1EBDF"><circle cx="530" cy="372" r="2.5"/><circle cx="558" cy="372" r="2.5"/><circle cx="586" cy="372" r="2.5"/></g>
<path d="M420 96 l12 30 30 12 -30 12 -12 30 -12 -30 -30 -12 30 -12 z" fill="#F26B3A"/>
<rect x="64" y="64" width="74" height="10" rx="5" fill="#132019"/>
"##;

const COFFEE: &str = r##"
<defs>
  <linearGradient id="cf-bg" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#EBDCC8"/><stop offset="1" stop-color="#D4B99A"/></linearGradient>
  <radialGradient id="cf-coffee" cx="0.42" cy="0.38" r="0.75"><stop offset="0" stop-color="#9A6239"/><stop offset="0.65" stop-color="#6D4125"/><stop offset="1" stop-color="#3D2214"/></radialGradient>
  <radialGradient id="cf-cup" cx="0.4" cy="0.32" r="0.8"><stop offset="0" stop-color="#FFFFFF"/><stop offset="1" stop-color="#EFE6D8"/></radialGradient>
</defs>
<rect width="800" height="500" fill="url(#cf-bg)"/>
<path d="M0 0 H800 V90 Q560 150 0 60 Z" fill="#F6ECDE" opacity="0.5"/>
<ellipse cx="392" cy="312" rx="236" ry="142" fill="#8F6C4C" opacity="0.28"/>
<ellipse cx="386" cy="286" rx="222" ry="136" fill="#F8F0E4"/>
<ellipse cx="386" cy="280" rx="182" ry="112" fill="#EADFCE"/>
<circle cx="386" cy="274" r="142" fill="url(#cf-cup)"/>
<circle cx="386" cy="274" r="110" fill="#D8CDBC"/>
<circle cx="386" cy="274" r="102" fill="url(#cf-coffee)"/>
<path d="M326 274 q28 -46 60 -8 q28 34 58 -16 q-36 68 -86 34 q-24 -14 -32 8" fill="none" stroke="#F1D3AC" stroke-width="9" stroke-linecap="round" opacity="0.9"/>
<path d="M360 300 q22 -22 44 2" fill="none" stroke="#F1D3AC" stroke-width="7" stroke-linecap="round" opacity="0.75"/>
<path d="M518 246 a52 52 0 1 1 -10 92" fill="none" stroke="#F4EBDD" stroke-width="22" stroke-linecap="round"/>
<path d="M518 246 a52 52 0 1 1 -10 92" fill="none" stroke="#CDBFA9" stroke-width="4" stroke-linecap="round" opacity="0.4"/>
<g fill="none" stroke="#FFF8EE" stroke-width="7" stroke-linecap="round" opacity="0.62">
  <path d="M338 88 q-20 28 2 52 q18 22 -2 46"/><path d="M392 70 q-22 32 2 58 q20 24 -2 50"/><path d="M446 90 q-18 26 2 48 q16 20 -2 42"/>
</g>
<g transform="rotate(-28 158 392)"><ellipse cx="158" cy="392" rx="38" ry="25" fill="#4A2A1B"/><path d="M124 386 q34 16 68 4" fill="none" stroke="#8D5B3D" stroke-width="5" stroke-linecap="round"/></g>
<g transform="rotate(24 642 396)"><ellipse cx="642" cy="396" rx="36" ry="24" fill="#3F2417"/><path d="M610 390 q32 14 64 4" fill="none" stroke="#875637" stroke-width="5" stroke-linecap="round"/></g>
<g transform="rotate(62 656 124)"><ellipse cx="656" cy="124" rx="30" ry="20" fill="#5B3521"/><path d="M630 118 q26 12 52 2" fill="none" stroke="#9A6948" stroke-width="4" stroke-linecap="round"/></g>
<circle cx="106" cy="122" r="30" fill="#F26B3A" opacity="0.9"/>
<circle cx="106" cy="122" r="12" fill="#FBE7D2"/>
"##;

const PAPER: &str = r##"
<defs>
  <linearGradient id="pa-bg" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#EFE6D5"/><stop offset="1" stop-color="#E2D5BF"/></linearGradient>
  <linearGradient id="pa-img" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#1E5B48"/><stop offset="1" stop-color="#3E8A70"/></linearGradient>
</defs>
<rect width="800" height="500" fill="url(#pa-bg)"/>
<g fill="#D7C7AE" opacity="0.7"><circle cx="70" cy="80" r="5"/><circle cx="94" cy="80" r="5"/><circle cx="118" cy="80" r="5"/><circle cx="70" cy="104" r="5"/><circle cx="94" cy="104" r="5"/><circle cx="118" cy="104" r="5"/></g>
<g transform="rotate(-3 400 256)">
  <rect x="132" y="54" width="544" height="410" rx="10" fill="#B8A58A" opacity="0.35"/>
  <rect x="120" y="42" width="544" height="410" rx="10" fill="#FDFAF2"/>
  <rect x="120" y="42" width="544" height="16" rx="8" fill="#132019"/>
  <rect x="162" y="88" width="150" height="10" rx="5" fill="#F26B3A"/>
  <rect x="162" y="118" width="360" height="28" rx="8" fill="#132019"/>
  <rect x="162" y="158" width="250" height="12" rx="6" fill="#A8A092" opacity="0.65"/>
  <rect x="162" y="200" width="212" height="176" rx="12" fill="#F6F3EC" stroke="#DDD3C2"/>
  <rect x="174" y="212" width="188" height="110" rx="8" fill="url(#pa-img)"/>
  <circle cx="316" cy="246" r="22" fill="#F6C98F"/>
  <path d="M174 302 L236 258 L276 286 L318 244 L362 294 V322 H174 Z" fill="#123E32" opacity="0.85"/>
  <rect x="174" y="336" width="150" height="8" rx="4" fill="#8A8578" opacity="0.55"/>
  <rect x="174" y="352" width="100" height="8" rx="4" fill="#8A8578" opacity="0.4"/>
  <rect x="398" y="200" width="48" height="48" rx="10" fill="#F26B3A"/>
  <g fill="#6A6F68"><rect x="460" y="204" width="164" height="9" rx="4.5"/><rect x="460" y="222" width="150" height="9" rx="4.5"/><rect x="460" y="240" width="122" height="9" rx="4.5"/></g>
  <g fill="#9B9A90"><rect x="398" y="272" width="226" height="9" rx="4.5"/><rect x="398" y="290" width="214" height="9" rx="4.5"/><rect x="398" y="308" width="196" height="9" rx="4.5"/><rect x="398" y="326" width="220" height="9" rx="4.5"/><rect x="398" y="344" width="142" height="9" rx="4.5"/></g>
  <rect x="162" y="398" width="460" height="2" fill="#DDD3C2"/>
  <rect x="162" y="414" width="130" height="9" rx="4.5" fill="#132019"/>
</g>
"##;

const INTERIOR: &str = r##"
<defs>
  <linearGradient id="in-bg" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#F3E6D3"/><stop offset="1" stop-color="#E3C8A8"/></linearGradient>
  <linearGradient id="in-floor" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#C88F69"/><stop offset="1" stop-color="#9B6045"/></linearGradient>
</defs>
<rect width="800" height="500" fill="url(#in-bg)"/>
<circle cx="620" cy="112" r="66" fill="#FFD9A6" opacity="0.9"/>
<path d="M100 500 V252 a168 168 0 0 1 336 0 V500 Z" fill="#1E5B48"/>
<path d="M146 500 V262 a122 122 0 0 1 244 0 V500 Z" fill="#E9B48D"/>
<path d="M192 500 V272 a76 76 0 0 1 152 0 V500 Z" fill="#132019"/>
<rect x="420" y="230" width="330" height="270" fill="#D99E76"/>
<path d="M470 500 V252 a96 96 0 0 1 192 0 V500 Z" fill="#F6EADA"/>
<path d="M512 500 V266 a54 54 0 0 1 108 0 V500 Z" fill="#7FA9A2"/>
<path d="M538 500 V280 a28 28 0 0 1 56 0 V500 Z" fill="#BBD6CB"/>
<rect y="440" width="800" height="60" fill="url(#in-floor)"/>
<g stroke="#8A563D" stroke-width="2" opacity="0.45"><path d="M0 460 H800"/><path d="M0 482 H800"/><path d="M240 440 V500"/><path d="M430 440 V500"/><path d="M610 440 V500"/></g>
<g fill="#F26B3A"><rect x="470" y="196" width="100" height="14" rx="6"/></g>
<path d="M520 196 V170" stroke="#132019" stroke-width="4"/>
<g transform="translate(648 340)">
  <path d="M0 96 q-12 -62 34 -96 q6 44 -14 96 z" fill="#1E5B48"/>
  <path d="M18 96 q44 -22 66 -78 q-52 6 -72 78 z" fill="#2F7560"/>
  <path d="M-10 96 q-46 -26 -58 -74 q50 4 66 74 z" fill="#3A8770"/>
  <rect x="-34" y="92" width="84" height="42" rx="10" fill="#F0E3D2"/>
  <rect x="-38" y="88" width="92" height="14" rx="7" fill="#D9C3A8"/>
</g>
<g fill="#132019" opacity="0.12"><ellipse cx="520" cy="470" rx="118" ry="16"/></g>
"##;

const PRODUCT: &str = r##"
<defs>
  <linearGradient id="pr-bg" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#10261F"/><stop offset="0.55" stop-color="#1C4A3D"/><stop offset="1" stop-color="#2F6B5A"/></linearGradient>
  <linearGradient id="pr-bar" x1="0" y1="1" x2="0" y2="0"><stop offset="0" stop-color="#1E5B48"/><stop offset="1" stop-color="#5BB294"/></linearGradient>
  <linearGradient id="pr-line" x1="0" y1="0" x2="1" y2="0"><stop offset="0" stop-color="#F8C29E"/><stop offset="1" stop-color="#F26B3A"/></linearGradient>
</defs>
<rect width="800" height="500" fill="url(#pr-bg)"/>
<circle cx="688" cy="86" r="110" fill="#3C8B72" opacity="0.35"/>
<circle cx="90" cy="430" r="150" fill="#0B1D18" opacity="0.5"/>
<g transform="rotate(-4 400 250)">
  <rect x="112" y="100" width="590" height="356" rx="24" fill="#07120F" opacity="0.35"/>
  <rect x="100" y="82" width="590" height="356" rx="22" fill="#FFFDF8"/>
  <path d="M100 104 a22 22 0 0 1 22 -22 h546 a22 22 0 0 1 22 22 v26 h-590 z" fill="#F3EFE6"/>
  <circle cx="128" cy="106" r="5" fill="#F26B3A"/><circle cx="146" cy="106" r="5" fill="#E8C36A"/><circle cx="164" cy="106" r="5" fill="#6FB79A"/>
  <rect x="190" y="100" width="176" height="12" rx="6" fill="#DDD6C8"/>
  <rect x="100" y="130" width="128" height="308" fill="#17392F"/>
  <rect x="120" y="152" width="64" height="10" rx="5" fill="#F8F2E7"/>
  <rect x="120" y="184" width="88" height="9" rx="4.5" fill="#7FB39F"/><rect x="120" y="208" width="72" height="9" rx="4.5" fill="#5A8B7A"/><rect x="120" y="232" width="84" height="9" rx="4.5" fill="#5A8B7A"/><rect x="120" y="256" width="60" height="9" rx="4.5" fill="#5A8B7A"/>
  <rect x="120" y="386" width="88" height="30" rx="10" fill="#F26B3A"/>
  <rect x="136" y="399" width="56" height="5" rx="2.5" fill="#FFF2EA" opacity="0.85"/>
  <rect x="252" y="152" width="150" height="14" rx="7" fill="#132019"/>
  <rect x="252" y="176" width="96" height="9" rx="4.5" fill="#A7A296"/>
  <g>
    <rect x="252" y="208" width="128" height="86" rx="14" fill="#F4EFE4"/>
    <rect x="268" y="224" width="52" height="8" rx="4" fill="#9A9588"/>
    <rect x="268" y="242" width="72" height="22" rx="6" fill="#132019"/>
    <rect x="268" y="276" width="30" height="6" rx="3" fill="#F26B3A"/>
    <rect x="394" y="208" width="128" height="86" rx="14" fill="#1E5B48"/>
    <rect x="410" y="224" width="52" height="8" rx="4" fill="#A7CDBF"/>
    <rect x="410" y="242" width="80" height="22" rx="6" fill="#F8F2E7"/>
    <rect x="410" y="276" width="44" height="6" rx="3" fill="#F6B18F"/>
    <rect x="536" y="208" width="128" height="86" rx="14" fill="#F4EFE4"/>
    <circle cx="566" cy="250" r="20" fill="#F26B3A" opacity="0.9"/>
    <rect x="598" y="232" width="48" height="8" rx="4" fill="#132019"/><rect x="598" y="250" width="34" height="7" rx="3.5" fill="#A7A296"/>
    <rect x="598" y="266" width="42" height="7" rx="3.5" fill="#A7A296"/>
  </g>
  <rect x="252" y="312" width="412" height="108" rx="16" fill="#F8F4EC"/>
  <g fill="url(#pr-bar)">
    <rect x="280" y="372" width="26" height="28" rx="6"/><rect x="320" y="354" width="26" height="46" rx="6"/><rect x="360" y="366" width="26" height="34" rx="6"/><rect x="400" y="338" width="26" height="62" rx="6"/><rect x="440" y="350" width="26" height="50" rx="6"/><rect x="480" y="326" width="26" height="74" rx="6"/>
  </g>
  <rect x="520" y="326" width="26" height="74" rx="6" fill="#F26B3A"/>
  <path d="M280 344 C330 336 360 350 400 322 C448 290 480 312 550 300" fill="none" stroke="url(#pr-line)" stroke-width="4" stroke-linecap="round"/>
  <g fill="#FFFDF8" stroke="#F26B3A" stroke-width="3"><circle cx="280" cy="344" r="5"/><circle cx="400" cy="322" r="5"/><circle cx="550" cy="300" r="5"/></g>
  <rect x="264" y="322" width="68" height="8" rx="4" fill="#132019"/>
</g>
<g>
  <rect x="592" y="60" width="154" height="48" rx="24" fill="#F26B3A"/>
  <circle cx="622" cy="84" r="10" fill="#FFF4EB"/><rect x="642" y="78" width="82" height="12" rx="6" fill="#FFF4EB" opacity="0.9"/>
</g>
<g fill="#F6F0E4" opacity="0.5"><circle cx="66" cy="92" r="4"/><circle cx="90" cy="92" r="4"/><circle cx="114" cy="92" r="4"/><circle cx="66" cy="116" r="4"/><circle cx="90" cy="116" r="4"/><circle cx="114" cy="116" r="4"/></g>
"##;

const CHART: &str = r##"
<defs>
  <linearGradient id="ch-bg" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#0F1D18"/><stop offset="0.6" stop-color="#16342B"/><stop offset="1" stop-color="#1E5041"/></linearGradient>
  <linearGradient id="ch-bar" x1="0" y1="1" x2="0" y2="0"><stop offset="0" stop-color="#2A6B57"/><stop offset="1" stop-color="#7AC7AA"/></linearGradient>
  <linearGradient id="ch-ember" x1="0" y1="1" x2="0" y2="0"><stop offset="0" stop-color="#C94E26"/><stop offset="1" stop-color="#FF9A70"/></linearGradient>
  <radialGradient id="ch-glow" cx="0.8" cy="0.2" r="0.6"><stop offset="0" stop-color="#F26B3A" stop-opacity="0.35"/><stop offset="1" stop-color="#F26B3A" stop-opacity="0"/></radialGradient>
</defs>
<rect width="800" height="500" fill="url(#ch-bg)"/>
<rect width="800" height="500" fill="url(#ch-glow)"/>
<circle cx="684" cy="86" r="138" fill="none" stroke="#F8DFC6" stroke-width="1.5" opacity="0.16"/>
<circle cx="684" cy="86" r="96" fill="none" stroke="#F8DFC6" stroke-width="1.5" opacity="0.12"/>
<g stroke="#F8DFC6" stroke-width="1" opacity="0.1"><path d="M0 110 H800"/><path d="M0 190 H800"/><path d="M0 270 H800"/><path d="M0 350 H800"/><path d="M0 430 H800"/></g>
<g>
  <rect x="92" y="330" width="54" height="100" rx="12" fill="url(#ch-bar)"/>
  <rect x="186" y="292" width="54" height="138" rx="12" fill="url(#ch-bar)"/>
  <rect x="280" y="312" width="54" height="118" rx="12" fill="url(#ch-bar)"/>
  <rect x="374" y="248" width="54" height="182" rx="12" fill="url(#ch-bar)"/>
  <rect x="468" y="214" width="54" height="216" rx="12" fill="url(#ch-bar)"/>
  <rect x="562" y="170" width="54" height="260" rx="12" fill="url(#ch-bar)"/>
  <rect x="656" y="118" width="54" height="312" rx="12" fill="url(#ch-ember)"/>
</g>
<path d="M119 336 C170 300 220 300 253 286 C320 258 360 270 401 238 C450 200 490 226 535 196 C580 166 610 180 683 104" fill="none" stroke="#F8DFC6" stroke-width="3" stroke-linecap="round" stroke-dasharray="1 12"/>
<g fill="#FFF8EE"><circle cx="119" cy="336" r="6"/><circle cx="253" cy="286" r="6"/><circle cx="401" cy="238" r="6"/><circle cx="535" cy="196" r="6"/></g>
<circle cx="683" cy="104" r="13" fill="#F26B3A"/><circle cx="683" cy="104" r="24" fill="none" stroke="#F26B3A" stroke-width="2" opacity="0.45"/>
<g>
  <rect x="92" y="64" width="146" height="46" rx="23" fill="#F8F1E6" opacity="0.1"/>
  <circle cx="118" cy="87" r="8" fill="#F26B3A"/><rect x="136" y="81" width="80" height="12" rx="6" fill="#F8F1E6" opacity="0.7"/>
</g>
<g fill="#F8F1E6" opacity="0.4"><rect x="92" y="452" width="30" height="6" rx="3"/><rect x="186" y="452" width="30" height="6" rx="3"/><rect x="280" y="452" width="30" height="6" rx="3"/><rect x="374" y="452" width="30" height="6" rx="3"/><rect x="468" y="452" width="30" height="6" rx="3"/><rect x="562" y="452" width="30" height="6" rx="3"/><rect x="656" y="452" width="30" height="6" rx="3"/></g>
"##;

const NIGHT: &str = r##"
<defs>
  <linearGradient id="ni-sky" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#09131F"/><stop offset="0.55" stop-color="#173545"/><stop offset="1" stop-color="#2E5D61"/></linearGradient>
  <linearGradient id="ni-water" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#163442"/><stop offset="1" stop-color="#081420"/></linearGradient>
</defs>
<rect width="800" height="500" fill="url(#ni-sky)"/>
<circle cx="606" cy="122" r="76" fill="#F8ECD2" opacity="0.16"/>
<circle cx="606" cy="122" r="48" fill="#F8ECD2"/>
<circle cx="588" cy="110" r="9" fill="#E7D8B9" opacity="0.7"/><circle cx="622" cy="136" r="6" fill="#E7D8B9" opacity="0.6"/>
<g fill="#F8ECD2"><circle cx="118" cy="78" r="2.5"/><circle cx="188" cy="130" r="1.8"/><circle cx="262" cy="62" r="2.2"/><circle cx="340" cy="112" r="1.6"/><circle cx="428" cy="70" r="2.4"/><circle cx="492" cy="154" r="1.8"/><circle cx="704" cy="74" r="2"/><circle cx="742" cy="180" r="2.4"/><circle cx="66" cy="170" r="1.8"/><circle cx="376" cy="42" r="1.5"/></g>
<path d="M0 308 L92 244 L160 286 L250 214 L330 286 L420 232 L512 296 L604 238 L700 292 L800 250 V380 H0 Z" fill="#0C1C27"/>
<rect y="330" width="800" height="170" fill="url(#ni-water)"/>
<g>
  <rect x="70" y="282" width="42" height="70" fill="#091520"/><rect x="84" y="268" width="14" height="16" fill="#091520"/>
  <rect x="124" y="258" width="56" height="94" fill="#0B1824"/><rect x="140" y="240" width="24" height="20" fill="#0B1824"/>
  <rect x="196" y="290" width="38" height="62" fill="#091520"/>
  <rect x="250" y="248" width="48" height="104" fill="#0C1A26"/><rect x="266" y="228" width="16" height="22" fill="#0C1A26"/>
  <rect x="328" y="274" width="66" height="78" fill="#091621"/><rect x="348" y="256" width="26" height="20" fill="#091621"/>
  <rect x="428" y="300" width="40" height="52" fill="#0A1723"/>
  <rect x="490" y="254" width="52" height="98" fill="#0C1A26"/><rect x="508" y="236" width="16" height="20" fill="#0C1A26"/>
  <rect x="566" y="286" width="72" height="66" fill="#091520"/>
  <rect x="662" y="264" width="46" height="88" fill="#0B1824"/><rect x="678" y="246" width="14" height="20" fill="#0B1824"/>
  <rect x="728" y="294" width="44" height="58" fill="#091621"/>
  <g fill="#F6B65B">
    <rect x="136" y="272" width="7" height="9" rx="1"/><rect x="152" y="272" width="7" height="9" rx="1" opacity="0.5"/><rect x="136" y="294" width="7" height="9" rx="1" opacity="0.5"/><rect x="160" y="294" width="7" height="9" rx="1"/>
    <rect x="262" y="262" width="7" height="9" rx="1"/><rect x="278" y="284" width="7" height="9" rx="1" opacity="0.55"/><rect x="262" y="306" width="7" height="9" rx="1" opacity="0.5"/>
    <rect x="340" y="288" width="7" height="9" rx="1" opacity="0.8"/><rect x="362" y="308" width="7" height="9" rx="1"/><rect x="376" y="288" width="7" height="9" rx="1" opacity="0.45"/>
    <rect x="500" y="268" width="7" height="9" rx="1"/><rect x="520" y="290" width="7" height="9" rx="1" opacity="0.55"/><rect x="500" y="312" width="7" height="9" rx="1"/>
    <rect x="674" y="280" width="7" height="9" rx="1" opacity="0.9"/><rect x="690" y="304" width="7" height="9" rx="1" opacity="0.5"/>
    <rect x="582" y="302" width="7" height="9" rx="1" opacity="0.65"/><rect x="606" y="316" width="7" height="9" rx="1" opacity="0.5"/>
  </g>
</g>
<g opacity="0.35">
  <rect x="270" y="356" width="250" height="3" rx="1.5" fill="#F6B65B"/><rect x="320" y="374" width="190" height="3" rx="1.5" fill="#F6B65B"/><rect x="360" y="396" width="150" height="2.5" rx="1.25" fill="#F6B65B"/><rect x="410" y="424" width="90" height="2.5" rx="1.25" fill="#F8ECD2"/>
  <circle cx="606" cy="376" r="24" fill="#F8ECD2" opacity="0.25"/><rect x="584" y="398" width="44" height="3" rx="1.5" fill="#F8ECD2"/>
</g>
<g fill="#F26B3A"><circle cx="222" cy="366" r="5"/><circle cx="392" cy="346" r="4"/><circle cx="704" cy="372" r="4"/></g>
<path d="M70 414 q80 -10 170 0" stroke="#0A1620" stroke-width="12" stroke-linecap="round" fill="none"/>
<g fill="#0A1620"><rect x="84" y="372" width="8" height="46"/><rect x="216" y="378" width="8" height="38"/></g>
"##;

const GARDEN: &str = r##"
<defs>
  <linearGradient id="ga-bg" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#E7EEDF"/><stop offset="0.55" stop-color="#CFE0CD"/><stop offset="1" stop-color="#A9C8BA"/></linearGradient>
  <linearGradient id="ga-pond" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#A7D3CC"/><stop offset="1" stop-color="#5E9F9B"/></linearGradient>
  <linearGradient id="ga-leaf" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#2F7A63"/><stop offset="1" stop-color="#164536"/></linearGradient>
</defs>
<rect width="800" height="500" fill="url(#ga-bg)"/>
<path d="M0 0 L280 0 L140 500 L0 500 Z" fill="#FFFFFF" opacity="0.22"/>
<path d="M520 0 L610 0 L460 500 L370 500 Z" fill="#FFFFFF" opacity="0.16"/>
<ellipse cx="470" cy="330" rx="270" ry="128" fill="url(#ga-pond)"/>
<ellipse cx="470" cy="330" rx="270" ry="128" fill="none" stroke="#E8F3E5" stroke-width="5" opacity="0.55"/>
<ellipse cx="520" cy="318" rx="92" ry="36" fill="none" stroke="#E8F3E5" stroke-width="2.5" opacity="0.5"/>
<ellipse cx="430" cy="352" rx="60" ry="22" fill="none" stroke="#E8F3E5" stroke-width="2" opacity="0.4"/>
<g>
  <path d="M540 336 q30 -22 74 -6 q-30 24 -74 6 z" fill="#F26B3A"/><path d="M614 330 l22 -14 l-4 24 z" fill="#F26B3A"/><circle cx="556" cy="330" r="3.5" fill="#132019"/>
  <path d="M366 352 q-28 -18 -64 -4 q26 20 64 4 z" fill="#F8E9D2"/><path d="M302 348 l-18 -10 l4 20 z" fill="#F8E9D2"/><circle cx="352" cy="347" r="3" fill="#132019"/>
</g>
<g fill="url(#ga-leaf)">
  <path d="M60 500 q-22 -150 104 -226 q26 128 -58 226 z"/>
  <path d="M132 500 q48 -132 176 -166 q-26 120 -118 166 z" fill="#1E5B48"/>
  <path d="M-10 500 q6 -150 74 -210 q40 106 -12 210 z" fill="#183F33"/>
  <path d="M676 500 q-34 -138 62 -216 q48 110 -8 216 z"/>
  <path d="M748 500 q18 -118 64 -158 l-8 158 z" fill="#1E5B48"/>
  <path d="M620 500 q14 -96 78 -140 q14 84 -30 140 z" fill="#2F7A63"/>
</g>
<g stroke="#8FBFA6" stroke-width="2" fill="none" opacity="0.4">
  <path d="M84 500 q10 -104 68 -190"/><path d="M152 500 q48 -90 128 -132"/><path d="M700 500 q10 -96 52 -174"/><path d="M634 500 q24 -74 64 -116"/>
</g>
<g fill="#F26B3A">
  <circle cx="196" cy="208" r="17"/><circle cx="196" cy="208" r="5" fill="#F8D8A8"/>
  <circle cx="236" cy="248" r="11" opacity="0.85"/><circle cx="236" cy="248" r="3.5" fill="#F8D8A8"/>
  <circle cx="608" cy="142" r="13" opacity="0.9"/><circle cx="608" cy="142" r="4" fill="#F8D8A8"/>
  <circle cx="646" cy="184" r="8" opacity="0.75"/>
</g>
<g fill="#F8F2E6"><circle cx="270" cy="104" r="4"/><circle cx="318" cy="72" r="2.5"/><circle cx="456" cy="96" r="3"/><circle cx="516" cy="58" r="2.2"/><circle cx="688" cy="82" r="3.2"/></g>
"##;

const ALPINE: &str = r##"
<defs>
  <linearGradient id="al-sky" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#BFD9E6"/><stop offset="0.6" stop-color="#E9E2D4"/><stop offset="1" stop-color="#F7D8B6"/></linearGradient>
  <linearGradient id="al-lake" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#6D9DAA"/><stop offset="1" stop-color="#244552"/></linearGradient>
</defs>
<rect width="800" height="500" fill="url(#al-sky)"/>
<circle cx="166" cy="122" r="66" fill="#FFF4DE" opacity="0.9"/>
<path d="M0 346 L136 196 L214 272 L318 128 L424 278 L512 190 L630 318 L724 216 L800 300 V380 H0 Z" fill="#9FB8C5"/>
<path d="M90 244 L136 196 L176 238 L146 228 L130 244 L114 230 Z" fill="#F8F5EE"/>
<path d="M266 184 L318 128 L364 188 L332 172 L314 190 L298 170 Z" fill="#FFFFFF"/>
<path d="M478 224 L512 190 L550 228 L524 214 L510 230 L496 214 Z" fill="#FFFFFF"/>
<path d="M0 360 L160 260 L284 348 L392 258 L510 350 L636 270 L800 360 V420 H0 Z" fill="#3D5C69"/>
<path d="M160 260 L208 296 L178 288 L162 302 L144 284 Z" fill="#F3F2EE"/>
<path d="M392 258 L440 296 L410 288 L394 302 L374 282 Z" fill="#F3F2EE"/>
<path d="M636 270 L686 306 L654 298 L638 312 L620 292 Z" fill="#F3F2EE"/>
<rect y="390" width="800" height="110" fill="url(#al-lake)"/>
<g opacity="0.32">
  <path d="M0 420 L160 380 L284 420 L392 386 L510 420 L636 388 L800 420 V500 H0 Z" fill="#143340"/>
</g>
<g opacity="0.6">
  <rect x="80" y="430" width="260" height="3" rx="1.5" fill="#D8EBEF"/><rect x="380" y="448" width="300" height="3" rx="1.5" fill="#D8EBEF"/><rect x="150" y="470" width="180" height="2.6" rx="1.3" fill="#D8EBEF"/>
</g>
<g fill="#122B2B">
  <path d="M64 446 L98 360 L132 446 Z"/><path d="M44 420 L98 338 L152 420 Z"/><rect x="94" y="440" width="8" height="32"/>
  <path d="M708 448 L738 372 L768 448 Z"/><path d="M690 424 L738 350 L786 424 Z"/><rect x="734" y="442" width="8" height="30"/>
  <path d="M646 452 L666 402 L686 452 Z" opacity="0.8"/>
</g>
<path d="M360 422 q44 -16 88 0 q-44 14 -88 0 z" fill="#F26B3A" opacity="0.9"/>
<g fill="#F8F4EC" opacity="0.7"><circle cx="320" cy="72" r="3"/><circle cx="366" cy="94" r="2"/><circle cx="548" cy="82" r="3"/><circle cx="612" cy="112" r="2"/><circle cx="452" cy="62" r="1.8"/></g>
"##;

const SALE: &str = r##"
<defs>
  <radialGradient id="sa-bg" cx="0.25" cy="0.2" r="1"><stop offset="0" stop-color="#FF9563"/><stop offset="0.55" stop-color="#F26B3A"/><stop offset="1" stop-color="#C9431D"/></radialGradient>
  <linearGradient id="sa-cream" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#FFF8EC"/><stop offset="1" stop-color="#F3D9B8"/></linearGradient>
</defs>
<rect width="800" height="500" fill="url(#sa-bg)"/>
<circle cx="640" cy="110" r="160" fill="#FFB183" opacity="0.35"/>
<circle cx="100" cy="430" r="180" fill="#A82F12" opacity="0.25"/>
<g transform="rotate(-12 400 250)">
  <rect x="210" y="96" width="380" height="308" rx="36" fill="#9E3414" opacity="0.3"/>
  <rect x="196" y="82" width="380" height="308" rx="36" fill="url(#sa-cream)"/>
  <rect x="256" y="142" width="260" height="34" rx="17" fill="#132019"/>
  <rect x="256" y="200" width="196" height="20" rx="10" fill="#F26B3A"/>
  <rect x="256" y="240" width="160" height="14" rx="7" fill="#B7AC9B"/>
  <rect x="256" y="270" width="200" height="14" rx="7" fill="#B7AC9B"/>
  <rect x="256" y="320" width="118" height="34" rx="17" fill="#1E5B48"/>
  <circle cx="496" cy="330" r="34" fill="#F26B3A"/>
  <path d="M482 330 l10 10 l18 -20" fill="none" stroke="#FFF6EC" stroke-width="6" stroke-linecap="round" stroke-linejoin="round"/>
</g>
<circle cx="682" cy="330" r="44" fill="#132019"/>
<path d="M664 330 l12 12 l24 -26" fill="none" stroke="#F8D8A8" stroke-width="7" stroke-linecap="round" stroke-linejoin="round"/>
<g fill="#FFF3E4">
  <circle cx="98" cy="104" r="14"/><circle cx="136" cy="70" r="7"/><circle cx="708" cy="188" r="9"/><circle cx="748" cy="240" r="5"/><circle cx="78" cy="300" r="6"/>
</g>
<path d="M0 458 Q130 420 250 452 T500 448 T800 440 L800 500 L0 500 Z" fill="#B63A18" opacity="0.4"/>
<g fill="none" stroke="#FFD9B8" stroke-width="4" stroke-linecap="round" opacity="0.65"><path d="M108 220 q30 -34 68 -4"/><path d="M700 420 q28 -24 54 0"/></g>
"##;

const ABSTRACT: &str = r##"
<defs>
  <linearGradient id="ab-bg" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#F6F1E7"/><stop offset="1" stop-color="#E6DDCC"/></linearGradient>
  <radialGradient id="ab-a" cx="0.35" cy="0.3" r="0.8"><stop offset="0" stop-color="#4E9B82"/><stop offset="1" stop-color="#1E5B48"/></radialGradient>
  <radialGradient id="ab-b" cx="0.35" cy="0.3" r="0.8"><stop offset="0" stop-color="#FFA57D"/><stop offset="1" stop-color="#F26B3A"/></radialGradient>
  <linearGradient id="ab-arc" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#132019"/><stop offset="1" stop-color="#3A5D52"/></linearGradient>
</defs>
<rect width="800" height="500" fill="url(#ab-bg)"/>
<circle cx="296" cy="242" r="168" fill="url(#ab-a)"/>
<circle cx="516" cy="268" r="130" fill="url(#ab-b)"/>
<path d="M120 430 q120 -170 280 -120 q160 50 280 -70" fill="none" stroke="url(#ab-arc)" stroke-width="18" stroke-linecap="round"/>
<path d="M88 340 q160 -120 300 -40 q120 68 324 -20" fill="none" stroke="#F8F2E6" stroke-width="9" stroke-linecap="round" opacity="0.75"/>
<circle cx="646" cy="126" r="54" fill="none" stroke="#132019" stroke-width="3"/>
<circle cx="646" cy="126" r="16" fill="#132019"/>
<g fill="#132019" opacity="0.2"><circle cx="90" cy="86" r="5"/><circle cx="116" cy="86" r="5"/><circle cx="142" cy="86" r="5"/><circle cx="90" cy="112" r="5"/><circle cx="116" cy="112" r="5"/><circle cx="142" cy="112" r="5"/></g>
<path d="M650 380 l12 26 26 12 -26 12 -12 26 -12 -26 -26 -12 26 -12 z" fill="#1E5B48"/>
"##;

const MAP: &str = r##"
<defs>
  <linearGradient id="ma-bg" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#F4EFE3"/><stop offset="1" stop-color="#E7DDCB"/></linearGradient>
  <pattern id="ma-grid" width="56" height="56" patternUnits="userSpaceOnUse"><path d="M56 0 H0 V56" fill="none" stroke="#D8CDBA" stroke-width="1"/></pattern>
</defs>
<rect width="800" height="500" fill="url(#ma-bg)"/>
<rect width="800" height="500" fill="url(#ma-grid)"/>
<g fill="#DCE5D8">
  <rect x="60" y="70" width="140" height="96" rx="14"/><rect x="560" y="60" width="170" height="110" rx="14"/><rect x="80" y="320" width="150" height="120" rx="14"/>
  <rect x="596" y="310" width="130" height="130" rx="14"/><rect x="410" y="70" width="100" height="80" rx="14" fill="#E9DEC7"/>
</g>
<path d="M-20 250 C140 190 220 310 330 250 C450 184 540 300 820 210" fill="none" stroke="#9BC8D2" stroke-width="42" stroke-linecap="round" opacity="0.85"/>
<path d="M-20 250 C140 190 220 310 330 250 C450 184 540 300 820 210" fill="none" stroke="#D5EDF1" stroke-width="10" stroke-linecap="round" opacity="0.6"/>
<g stroke="#FFFDF8" stroke-width="10" stroke-linecap="round" fill="none"><path d="M40 420 L280 360 L430 420 L760 330"/><path d="M150 40 L230 200 L410 300 L560 460"/><path d="M470 30 L460 180 L660 260 L720 470"/></g>
<g stroke="#C8BAA2" stroke-width="2" stroke-dasharray="2 10" fill="none"><path d="M180 440 C260 360 330 380 400 300 C450 244 520 250 600 180"/></g>
<g>
  <path d="M180 430 c-26 0 -44 -18 -44 -42 c0 -30 44 -72 44 -72 s44 42 44 72 c0 24 -18 42 -44 42 z" fill="#1E5B48"/>
  <circle cx="180" cy="388" r="15" fill="#F8F2E6"/>
  <path d="M600 186 c-24 0 -42 -17 -42 -40 c0 -28 42 -68 42 -68 s42 40 42 68 c0 23 -18 40 -42 40 z" fill="#F26B3A"/>
  <circle cx="600" cy="146" r="14" fill="#FFF4EA"/>
  <circle cx="430" cy="300" r="13" fill="#132019"/><circle cx="430" cy="300" r="5" fill="#F8F2E6"/>
</g>
<g transform="translate(704 404)">
  <circle r="36" fill="#FFFDF8" stroke="#D8CDBA" stroke-width="2"/>
  <path d="M0 -24 L10 2 L0 -4 L-10 2 Z" fill="#F26B3A"/><path d="M0 24 L-10 -2 L0 4 L10 -2 Z" fill="#B9AF9E"/>
  <text x="0" y="-26" font-family="Arial, sans-serif" font-size="10" font-weight="700" fill="#132019" text-anchor="middle" transform="translate(0 -8)">N</text>
</g>
<rect x="52" y="36" width="126" height="42" rx="21" fill="#132019"/>
<rect x="76" y="52" width="78" height="10" rx="5" fill="#F8F2E6"/>
<circle cx="64" cy="57" r="6" fill="#F26B3A"/>
"##;

const STUDIO: &str = r##"
<defs>
  <linearGradient id="st-wall" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#F4EBDD"/><stop offset="1" stop-color="#E8D9C4"/></linearGradient>
  <linearGradient id="st-sun" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#FFEFC9"/><stop offset="1" stop-color="#F9C285"/></linearGradient>
  <linearGradient id="st-floor" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#C28E69"/><stop offset="1" stop-color="#9C6B4C"/></linearGradient>
</defs>
<rect width="800" height="500" fill="url(#st-wall)"/>
<rect y="376" width="800" height="124" fill="url(#st-floor)"/>
<g stroke="#8B5C40" stroke-width="2" opacity="0.35"><path d="M0 400 H800"/><path d="M0 436 H800"/><path d="M0 476 H800"/><path d="M180 376 V500"/><path d="M420 376 V500"/><path d="M640 376 V500"/></g>
<rect x="70" y="62" width="236" height="250" rx="10" fill="#FFFDF8"/>
<rect x="84" y="76" width="208" height="222" rx="6" fill="url(#st-sun)"/>
<path d="M188 76 V298 M84 190 H292" stroke="#FFFDF8" stroke-width="8"/>
<path d="M70 312 L292 330 L460 500 L70 500 Z" fill="#FFE9BE" opacity="0.35"/>
<g fill="#1E5B48">
  <path d="M438 310 L590 310 L622 342 L406 342 Z" fill="#C47A52"/>
  <rect x="420" y="342" width="188" height="10" rx="4" fill="#9C5D3E"/>
  <rect x="430" y="352" width="9" height="76" rx="3" fill="#132019"/><rect x="588" y="352" width="9" height="76" rx="3" fill="#132019"/>
</g>
<rect x="464" y="268" width="98" height="44" rx="8" fill="#132019"/>
<rect x="472" y="276" width="82" height="28" rx="4" fill="#3F7C68"/>
<rect x="498" y="310" width="30" height="8" fill="#132019"/>
<g fill="#F8F2E6"><rect x="506" y="286" width="22" height="3" rx="1.5"/><rect x="500" y="294" width="34" height="3" rx="1.5"/></g>
<g transform="translate(690 252)">
  <rect x="-36" y="62" width="72" height="62" rx="14" fill="#F26B3A"/>
  <path d="M0 64 q-40 -26 -38 -78 q44 12 38 78 z" fill="#1E5B48"/>
  <path d="M4 64 q34 -34 64 -30 q-26 38 -64 30 z" fill="#2F7560"/>
  <path d="M-4 64 q-44 -6 -62 -42 q42 2 62 42 z" fill="#3A8770"/>
</g>
<g>
  <rect x="334" y="92" width="86" height="112" rx="6" fill="#FFFDF8"/>
  <rect x="344" y="102" width="66" height="66" rx="4" fill="#1E5B48"/>
  <circle cx="377" cy="132" r="18" fill="#F6C98F"/>
  <rect x="344" y="178" width="46" height="6" rx="3" fill="#B9AE9D"/>
  <rect x="440" y="112" width="70" height="86" rx="6" fill="#FFFDF8"/>
  <rect x="448" y="120" width="54" height="54" rx="4" fill="#F26B3A"/>
  <path d="M448 174 L474 144 L502 174 Z" fill="#132019"/>
</g>
<ellipse cx="520" cy="474" rx="150" ry="14" fill="#132019" opacity="0.16"/>
<g transform="translate(150 396)">
  <ellipse cx="40" cy="78" rx="52" ry="10" fill="#132019" opacity="0.14"/>
  <rect x="8" y="20" width="64" height="58" rx="14" fill="#1E5B48"/>
  <path d="M24 20 q16 -34 32 0" fill="none" stroke="#132019" stroke-width="7"/>
  <rect x="-4" y="34" width="14" height="44" rx="7" fill="#132019"/><rect x="70" y="34" width="14" height="44" rx="7" fill="#132019"/>
</g>
"##;
