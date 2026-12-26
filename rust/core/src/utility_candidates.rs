// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
//! 便利変換の候補 (本家 Meltype の Conversion/Utility 相当)。
//! 打った英字の全体が対象のもの (hex(dadada)・2d6・\alpha など) は
//! [`raw_candidates`]、読みが対象のもの (おみくじ・たいむすたんぷ) は
//! 個別の関数で返す。候補の並びは本家に合わせる。
//! 異体字・元素名・化学式・証券コードは辞書 (domain-variant-kanji.txt・
//! chemical-elements.txt など) の取り込みで候補に出る。
use chrono::{
    DateTime, Datelike, FixedOffset, NaiveDate, NaiveDateTime, Offset, TimeZone, Timelike,
};

// ---------------------------------------------------------------------------
// 乱数 (UUID・ダイス)。OS の乱数が取れればそれを使い、取れない環境
// (wasm など) では時刻とカウンタを混ぜた splitmix64 に落とす。
// ---------------------------------------------------------------------------

fn fill_random(buffer: &mut [u8]) {
    #[cfg(all(feature = "filesystem", unix))]
    {
        use std::io::Read;
        if let Ok(mut file) = std::fs::File::open("/dev/urandom") {
            if file.read_exact(buffer).is_ok() {
                return;
            }
        }
    }
    #[cfg(windows)]
    {
        #[link(name = "bcrypt")]
        unsafe extern "system" {
            fn BCryptGenRandom(
                algorithm: *mut core::ffi::c_void,
                buffer: *mut u8,
                length: u32,
                flags: u32,
            ) -> i32;
        }
        // BCRYPT_USE_SYSTEM_PREFERRED_RNG
        let status = unsafe {
            BCryptGenRandom(
                core::ptr::null_mut(),
                buffer.as_mut_ptr(),
                buffer.len() as u32,
                2,
            )
        };
        if status == 0 {
            return;
        }
    }
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut state = chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0) as u64
        ^ COUNTER.fetch_add(0x9E3779B97F4A7C15, Ordering::Relaxed);
    #[cfg(not(target_arch = "wasm32"))]
    {
        state ^= (std::process::id() as u64) << 32;
    }
    for chunk in buffer.chunks_mut(8) {
        state = state.wrapping_add(0x9E3779B97F4A7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
        z ^= z >> 31;
        chunk.copy_from_slice(&z.to_le_bytes()[..chunk.len()]);
    }
}

fn random_below(bound: u32) -> u32 {
    // 剰余の偏りを避けるため、範囲外の値を捨てて引き直す。
    let limit = u32::MAX - u32::MAX % bound;
    loop {
        let mut bytes = [0u8; 4];
        fill_random(&mut bytes);
        let value = u32::from_le_bytes(bytes);
        if value < limit {
            return value % bound;
        }
    }
}

// ---------------------------------------------------------------------------
// 色コード変換 hex() / rgb() / rgba() / hsl() / hsla()
// ---------------------------------------------------------------------------

fn round_half_away(value: f64) -> f64 {
    value.round()
}

fn alpha_byte(alpha: Option<f64>) -> u8 {
    alpha.map_or(255, |a| round_half_away(a * 255.0) as u8)
}

fn format_alpha(alpha: f64) -> String {
    let rounded = round_half_away(alpha * 1000.0) / 1000.0;
    let text = format!("{rounded:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn rgb_to_hsl(r: u8, g: u8, b: u8) -> (i32, i32, i32) {
    let (r, g, b) = (r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let l = (max + min) / 2.0;
    if d == 0.0 {
        return (0, 0, round_half_away(l * 100.0) as i32);
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if max == r {
        ((g - b) / d + if g < b { 6.0 } else { 0.0 }) * 60.0
    } else if max == g {
        ((b - r) / d + 2.0) * 60.0
    } else {
        ((r - g) / d + 4.0) * 60.0
    };
    (
        ((round_half_away(h) as i32 % 360) + 360) % 360,
        round_half_away(s * 100.0) as i32,
        round_half_away(l * 100.0) as i32,
    )
}

fn hsl_to_rgb(h_deg: f64, s_pct: f64, l_pct: f64) -> (u8, u8, u8) {
    let h = ((h_deg % 360.0) + 360.0) % 360.0 / 360.0;
    let s = s_pct / 100.0;
    let l = l_pct / 100.0;
    if s == 0.0 {
        let gray = round_half_away(l * 255.0) as u8;
        return (gray, gray, gray);
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let hue = |mut t: f64| {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 1.0 / 2.0 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    (
        round_half_away(hue(h + 1.0 / 3.0) * 255.0) as u8,
        round_half_away(hue(h) * 255.0) as u8,
        round_half_away(hue(h - 1.0 / 3.0) * 255.0) as u8,
    )
}

fn color_candidates(r: u8, g: u8, b: u8, alpha: Option<f64>) -> Vec<String> {
    let mut result: Vec<String> = Vec::new();
    let mut add = |text: String| {
        if !result.contains(&text) {
            result.push(text);
        }
    };
    let (h, s, l) = rgb_to_hsl(r, g, b);
    if let Some(a) = alpha {
        let ab = alpha_byte(alpha);
        add(format!("#{r:02x}{g:02x}{b:02x}{ab:02x}"));
        add(format!("#{r:02X}{g:02X}{b:02X}{ab:02X}"));
        add(format!("rgba({r}, {g}, {b}, {})", format_alpha(a)));
        add(format!("hsla({h}, {s}%, {l}%, {})", format_alpha(a)));
    } else {
        add(format!("#{r:02x}{g:02x}{b:02x}"));
        add(format!("#{r:02X}{g:02X}{b:02X}"));
        add(format!("rgb({r}, {g}, {b})"));
        add(format!("hsl({h}, {s}%, {l}%)"));
    }
    result
}

/// `rgb(59,130,246)` の引数を、区切り (カンマ・空白・スラッシュ) で分ける。
/// 本家の正規表現と同じく、成分の区切りはカンマか空白、透明度はカンマかスラッシュ。
fn split_color_args(args: &str) -> Option<Vec<String>> {
    let mut parts: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut chars = args.chars().peekable();
    while let Some(c) = chars.next() {
        if c == ',' || c == '/' || c.is_whitespace() {
            if !current.is_empty() {
                parts.push(std::mem::take(&mut current));
            }
            // 区切りの連続 (", " など) は 1 つとして読む。ただし成分が
            // そろっていない段階でのスラッシュは透明度の区切りだけに使う。
            while chars
                .peek()
                .is_some_and(|next| *next == ',' || next.is_whitespace())
            {
                chars.next();
            }
        } else {
            current.push(c);
        }
    }
    if !current.is_empty() {
        parts.push(current);
    }
    (3..=4).contains(&parts.len()).then_some(parts)
}

fn parse_alpha(text: &str) -> Option<f64> {
    if let Some(percent) = text.strip_suffix('%') {
        let value: f64 = percent.parse().ok()?;
        (0.0..=100.0).contains(&value).then_some(value / 100.0)
    } else {
        if !text.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
            return None;
        }
        let value: f64 = text.parse().ok()?;
        (0.0..=1.0).contains(&value).then_some(value)
    }
}

fn parse_decimal(text: &str, signed: bool) -> Option<f64> {
    let body = if signed {
        text.strip_prefix('-').unwrap_or(text)
    } else {
        text
    };
    if body.is_empty()
        || !body.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        || body.matches('.').count() > 1
    {
        return None;
    }
    text.parse().ok()
}

pub fn color_function(name: &str, args: &str) -> Option<Vec<String>> {
    match name {
        "hex" => {
            let hex = args.strip_prefix('#').unwrap_or(args);
            if !matches!(hex.len(), 3 | 4 | 6 | 8) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            let nibble = |c: u8| {
                let n = (c as char).to_digit(16).unwrap() as u8;
                (n << 4) | n
            };
            let byte = |s: &str| u8::from_str_radix(s, 16).unwrap();
            let bytes = hex.as_bytes();
            let (r, g, b, alpha) = match hex.len() {
                3 => (nibble(bytes[0]), nibble(bytes[1]), nibble(bytes[2]), None),
                4 => (
                    nibble(bytes[0]),
                    nibble(bytes[1]),
                    nibble(bytes[2]),
                    Some(nibble(bytes[3]) as f64 / 255.0),
                ),
                6 => (byte(&hex[0..2]), byte(&hex[2..4]), byte(&hex[4..6]), None),
                _ => (
                    byte(&hex[0..2]),
                    byte(&hex[2..4]),
                    byte(&hex[4..6]),
                    Some(byte(&hex[6..8]) as f64 / 255.0),
                ),
            };
            let mut result = Vec::new();
            if matches!(hex.len(), 3 | 4) {
                result.push(format!("#{}", hex.to_ascii_lowercase()));
            }
            for candidate in color_candidates(r, g, b, alpha) {
                if !result.contains(&candidate) {
                    result.push(candidate);
                }
            }
            Some(result)
        }
        "rgb" | "rgba" => {
            let parts = split_color_args(args)?;
            let mut rgb = [0u8; 3];
            for (slot, part) in rgb.iter_mut().zip(&parts) {
                if part.is_empty() || part.len() > 3 || !part.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                *slot = part.parse::<u16>().ok().filter(|v| *v <= 255)? as u8;
            }
            let alpha = match parts.get(3) {
                Some(text) => Some(parse_alpha(text)?),
                None => None,
            };
            Some(color_candidates(rgb[0], rgb[1], rgb[2], alpha))
        }
        "hsl" | "hsla" => {
            let parts = split_color_args(args)?;
            let h = parse_decimal(&parts[0], true)?;
            let s = parse_decimal(parts[1].strip_suffix('%')?, false)?;
            let l = parse_decimal(parts[2].strip_suffix('%')?, false)?;
            if !(0.0..=100.0).contains(&s) || !(0.0..=100.0).contains(&l) {
                return None;
            }
            let alpha = match parts.get(3) {
                Some(text) => Some(parse_alpha(text)?),
                None => None,
            };
            let (r, g, b) = hsl_to_rgb(h, s, l);
            Some(color_candidates(r, g, b, alpha))
        }
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// UNIX 時刻 ⇔ ISO 8601 unix() / iso() / epoch()、読み たいむすたんぷ・えぽっく
// ---------------------------------------------------------------------------

fn zone(timezone: &str) -> chrono_tz::Tz {
    timezone.parse().unwrap_or(chrono_tz::Asia::Tokyo)
}

fn local_offset(now: NaiveDateTime, timezone: &str) -> DateTime<FixedOffset> {
    let zone = zone(timezone);
    let local = zone
        .from_local_datetime(&now)
        .earliest()
        .unwrap_or_else(|| zone.from_utc_datetime(&now));
    local.with_timezone(&local.offset().fix())
}

fn fraction_text(nanos: u32) -> String {
    if nanos == 0 {
        return String::new();
    }
    // 本家は 100 ナノ秒単位 (小数 7 桁) まで出し、末尾の 0 は省く。
    let text = format!(".{:07}", nanos / 100);
    text.trim_end_matches('0').to_owned()
}

pub fn timestamp_candidates(timestamp: DateTime<FixedOffset>, unix_first: bool) -> Vec<String> {
    let local = timestamp;
    let utc = timestamp.with_timezone(&FixedOffset::east_opt(0).unwrap());
    let localized = format!(
        "{}{}",
        local.format("%Y-%m-%dT%H:%M:%S"),
        fraction_text(local.nanosecond())
    ) + &local.format("%:z").to_string();
    let utc_text = format!(
        "{}{}Z",
        utc.format("%Y-%m-%dT%H:%M:%S"),
        fraction_text(utc.nanosecond())
    );
    let seconds = timestamp.timestamp().to_string();
    let milliseconds = timestamp.timestamp_millis().to_string();
    let plain = local.format("%Y-%m-%d %H:%M:%S").to_string();
    if unix_first {
        vec![seconds, milliseconds, localized, utc_text, plain]
    } else {
        vec![localized, utc_text, seconds, milliseconds, plain]
    }
}

fn parse_timestamp(
    args: &str,
    now: NaiveDateTime,
    timezone: &str,
) -> Option<(DateTime<FixedOffset>, bool)> {
    let zone = zone(timezone);
    let local_now = local_offset(now, timezone);
    match args.to_ascii_lowercase().as_str() {
        "" | "now" => return Some((local_now, false)),
        "today" | "tomorrow" | "yesterday" => {
            let days = match args.to_ascii_lowercase().as_str() {
                "tomorrow" => 1,
                "yesterday" => -1,
                _ => 0,
            };
            let date = now.date() + chrono::Duration::days(days);
            let midnight = date.and_hms_opt(0, 0, 0)?;
            return Some((local_offset(midnight, timezone), false));
        }
        _ => {}
    }
    // ISO 8601 (yyyy-MM-dd'T'HH:mm[:ss[.fffffff]]、末尾は Z・±hh:mm・なし=現地)
    if let Some(parsed) = parse_iso(args, zone) {
        return Some((parsed, false));
    }
    // 日付だけ (yyyy-MM-dd・yyyyMMdd・yyyyMMddHHmmss) は現地の 0 時 / その時刻。
    let digits = |text: &str| text.bytes().all(|b| b.is_ascii_digit());
    let calendar = if args.len() == 10 && digits(&args.replace('-', "")) {
        NaiveDate::parse_from_str(args, "%Y-%m-%d")
            .ok()
            .map(|date| date.and_hms_opt(0, 0, 0).unwrap())
    } else if args.len() == 8 && digits(args) {
        NaiveDate::parse_from_str(args, "%Y%m%d")
            .ok()
            .map(|date| date.and_hms_opt(0, 0, 0).unwrap())
    } else if args.len() == 14 && digits(args) {
        NaiveDateTime::parse_from_str(args, "%Y%m%d%H%M%S").ok()
    } else {
        None
    };
    if let Some(naive) = calendar {
        return Some((local_offset(naive, timezone), false));
    }
    // 数字は桁数で秒・ミリ秒・マイクロ秒・ナノ秒を区別する (頭の 0 は数えない)。
    let value: i64 = args.parse().ok()?;
    if !args
        .strip_prefix(['-', '+'])
        .unwrap_or(args)
        .bytes()
        .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let digit_count = args.trim_start_matches(['-', '+', '0']).len();
    let utc = FixedOffset::east_opt(0).unwrap();
    let timestamp = match digit_count {
        0..=10 => utc.timestamp_opt(value, 0).single()?,
        11..=13 => utc.timestamp_millis_opt(value).single()?,
        14..=16 => utc.timestamp_micros(value).single()?,
        _ => utc
            .timestamp_opt(
                value.div_euclid(1_000_000_000),
                value.rem_euclid(1_000_000_000) as u32,
            )
            .single()?,
    };
    Some((timestamp.with_timezone(&local_now.offset().fix()), true))
}

fn parse_iso(args: &str, zone: chrono_tz::Tz) -> Option<DateTime<FixedOffset>> {
    let upper = args.to_ascii_uppercase();
    let (date_text, time_text) = upper.split_once('T')?;
    let date = NaiveDate::parse_from_str(date_text, "%Y-%m-%d").ok()?;
    if date_text.len() != 10 {
        return None;
    }
    // 末尾の Z / ±hh:mm を切り離す
    let (time_text, offset) = if let Some(stripped) = time_text.strip_suffix('Z') {
        (stripped, Some(FixedOffset::east_opt(0).unwrap()))
    } else if let Some(position) = time_text.rfind(['+', '-']) {
        let (time, offset_text) = time_text.split_at(position);
        let sign = if offset_text.starts_with('-') { -1 } else { 1 };
        let body = &offset_text[1..];
        let (hours, minutes) = body.split_once(':')?;
        if hours.len() != 2 || minutes.len() != 2 {
            return None;
        }
        let seconds =
            sign * (hours.parse::<i32>().ok()? * 3600 + minutes.parse::<i32>().ok()? * 60);
        (time, Some(FixedOffset::east_opt(seconds)?))
    } else {
        (time_text, None)
    };
    let mut fields = time_text.split(':');
    let hour_text = fields.next()?;
    let minute_text = fields.next()?;
    if hour_text.len() != 2 || minute_text.len() != 2 {
        return None;
    }
    let hour: u32 = hour_text.parse().ok()?;
    let minute: u32 = minute_text.parse().ok()?;
    let (second, nanos) = match fields.next() {
        None => (0, 0),
        Some(text) => {
            let (second_text, fraction) = match text.split_once(['.', ',']) {
                Some((second, fraction)) => (second, Some(fraction)),
                None => (text, None),
            };
            if second_text.len() != 2 {
                return None;
            }
            let second: u32 = second_text.parse().ok()?;
            let nanos = match fraction {
                None => 0,
                Some(fraction) => {
                    if fraction.is_empty() || !fraction.bytes().all(|b| b.is_ascii_digit()) {
                        return None;
                    }
                    // ナノ秒 (9 桁) 以降は捨てて読む
                    let mut padded = fraction.chars().take(9).collect::<String>();
                    while padded.len() < 9 {
                        padded.push('0');
                    }
                    padded.parse::<u32>().ok()?
                }
            };
            (second, nanos)
        }
    };
    if fields.next().is_some() {
        return None;
    }
    let naive = date.and_hms_nano_opt(hour, minute, second, nanos)?;
    match offset {
        Some(offset) => offset.from_local_datetime(&naive).single(),
        None => {
            let local = zone.from_local_datetime(&naive).earliest()?;
            Some(local.with_timezone(&local.offset().fix()))
        }
    }
}

pub fn timestamp_function(
    name: &str,
    args: &str,
    now: NaiveDateTime,
    timezone: &str,
) -> Option<Vec<String>> {
    if !matches!(name, "iso" | "unix" | "epoch") {
        return None;
    }
    let (timestamp, numeric) = parse_timestamp(args, now, timezone)?;
    // 数字を渡したら ISO を先に、now などを unix() で渡したら UNIX 時刻を先に出す。
    let unix_first = !numeric && name != "iso";
    // 表示の現地時刻は設定のタイムゾーンにそろえる。
    let zoned = zone(timezone).from_utc_datetime(&timestamp.naive_utc());
    let local = zoned.with_timezone(&zoned.offset().fix());
    Some(timestamp_candidates(local, unix_first))
}

/// 読み たいむすたんぷ・えぽっく で現在時刻の候補を出す。
pub fn timestamp_reading(now: NaiveDateTime, timezone: &str) -> Vec<String> {
    timestamp_candidates(local_offset(now, timezone), false)
}

// ---------------------------------------------------------------------------
// UUID uuid() / guid() / 裸の uuid・guid / 読み ゆーゆーあいでぃー
// ---------------------------------------------------------------------------

fn format_uuid(bytes: [u8; 16]) -> String {
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15]
    )
}

fn uuid_v4(fill: &mut dyn FnMut(&mut [u8])) -> String {
    let mut bytes = [0u8; 16];
    fill(&mut bytes);
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    format_uuid(bytes)
}

fn uuid_v7(now_millis: i64, fill: &mut dyn FnMut(&mut [u8])) -> String {
    let mut bytes = [0u8; 16];
    fill(&mut bytes);
    let millis = now_millis.max(0) as u64;
    bytes[0..6].copy_from_slice(&millis.to_be_bytes()[2..8]);
    bytes[6] = (bytes[6] & 0x0f) | 0x70;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    format_uuid(bytes)
}

/// mode は "" (v4・v7・大文字・ハイフンなし) / "v4" / "v7" / "n" (ハイフンなし先頭)。
pub fn uuid_candidates(mode: &str, now_millis: i64) -> Option<Vec<String>> {
    uuid_candidates_with(mode, now_millis, &mut fill_random)
}

fn uuid_candidates_with(
    mode: &str,
    now_millis: i64,
    fill: &mut dyn FnMut(&mut [u8]),
) -> Option<Vec<String>> {
    if !matches!(mode, "" | "v4" | "v7" | "n") {
        return None;
    }
    let v4 = uuid_v4(fill);
    let v7 = uuid_v7(now_millis, fill);
    let upper = v4.to_ascii_uppercase();
    let compact = v4.replace('-', "");
    Some(match mode {
        "v7" => vec![v7.clone(), v7.to_ascii_uppercase(), v7.replace('-', "")],
        "v4" => vec![v4, upper, compact],
        "n" => vec![compact, v7.replace('-', ""), v4, upper],
        _ => vec![v4, v7, upper, compact],
    })
}

/// 読み ゆーゆーあいでぃー で UUID v4・v7 候補を出す。
pub fn uuid_reading_candidates(now: NaiveDateTime, timezone: &str) -> Vec<String> {
    let millis = local_offset(now, timezone).timestamp_millis();
    uuid_candidates("", millis).unwrap_or_default()
}

pub fn uuid_function(
    name: &str,
    args: &str,
    now: NaiveDateTime,
    timezone: &str,
) -> Option<Vec<String>> {
    if !matches!(name, "uuid" | "guid") {
        return None;
    }
    let mode = crate::number_candidates::half_digits(args.trim()).to_ascii_lowercase();
    let millis = local_offset(now, timezone).timestamp_millis();
    uuid_candidates(&mode, millis)
}

// ---------------------------------------------------------------------------
// LaTeX 記号 \alpha → α など
// ---------------------------------------------------------------------------

const LATEX_SYMBOLS: &[(&str, &[&str])] = &[
    ("\\alpha", &["α"]),
    ("\\beta", &["β"]),
    ("\\gamma", &["γ"]),
    ("\\delta", &["δ"]),
    ("\\epsilon", &["ε"]),
    ("\\varepsilon", &["ε"]),
    ("\\zeta", &["ζ"]),
    ("\\eta", &["η"]),
    ("\\theta", &["θ"]),
    ("\\vartheta", &["ϑ", "θ"]),
    ("\\iota", &["ι"]),
    ("\\kappa", &["κ"]),
    ("\\lambda", &["λ"]),
    ("\\mu", &["μ"]),
    ("\\nu", &["ν"]),
    ("\\xi", &["ξ"]),
    ("\\pi", &["π"]),
    ("\\rho", &["ρ"]),
    ("\\sigma", &["σ"]),
    ("\\tau", &["τ"]),
    ("\\upsilon", &["υ"]),
    ("\\phi", &["φ"]),
    ("\\varphi", &["φ"]),
    ("\\chi", &["χ"]),
    ("\\psi", &["ψ"]),
    ("\\omega", &["ω"]),
    ("\\Gamma", &["Γ"]),
    ("\\Delta", &["Δ"]),
    ("\\Theta", &["Θ"]),
    ("\\Lambda", &["Λ"]),
    ("\\Xi", &["Ξ"]),
    ("\\Pi", &["Π"]),
    ("\\Sigma", &["Σ"]),
    ("\\Phi", &["Φ"]),
    ("\\Psi", &["Ψ"]),
    ("\\Omega", &["Ω"]),
    ("\\pm", &["±"]),
    ("\\mp", &["∓"]),
    ("\\times", &["×"]),
    ("\\div", &["÷"]),
    ("\\cdot", &["·", "・"]),
    ("\\neq", &["≠"]),
    ("\\ne", &["≠"]),
    ("\\le", &["≤", "≦"]),
    ("\\leq", &["≤", "≦"]),
    ("\\ge", &["≥", "≧"]),
    ("\\geq", &["≥", "≧"]),
    ("\\approx", &["≈", "≒"]),
    ("\\equiv", &["≡"]),
    ("\\sim", &["∼"]),
    ("\\propto", &["∝"]),
    ("\\ll", &["≪"]),
    ("\\gg", &["≫"]),
    ("\\in", &["∈"]),
    ("\\notin", &["∉"]),
    ("\\ni", &["∋"]),
    ("\\subset", &["⊂"]),
    ("\\supset", &["⊃"]),
    ("\\subseteq", &["⊆"]),
    ("\\supseteq", &["⊇"]),
    ("\\cup", &["∪"]),
    ("\\cap", &["∩"]),
    ("\\emptyset", &["∅"]),
    ("\\varnothing", &["∅"]),
    ("\\forall", &["∀"]),
    ("\\exists", &["∃"]),
    ("\\neg", &["¬"]),
    ("\\land", &["∧"]),
    ("\\lor", &["∨"]),
    ("\\sum", &["∑"]),
    ("\\prod", &["∏"]),
    ("\\int", &["∫"]),
    ("\\oint", &["∮"]),
    ("\\partial", &["∂"]),
    ("\\nabla", &["∇"]),
    ("\\infty", &["∞"]),
    ("\\sqrt", &["√"]),
    ("\\degree", &["°"]),
    ("\\therefore", &["∴"]),
    ("\\because", &["∵"]),
    ("\\cdots", &["⋯"]),
    ("\\ldots", &["…"]),
    ("\\to", &["→"]),
    ("\\rightarrow", &["→"]),
    ("\\leftarrow", &["←"]),
    ("\\leftrightarrow", &["↔"]),
    ("\\Rightarrow", &["⇒"]),
    ("\\Leftarrow", &["⇐"]),
    ("\\Leftrightarrow", &["⇔"]),
    ("\\iff", &["⇔"]),
    ("\\mapsto", &["↦"]),
];

pub fn latex_candidates(raw: &str) -> Option<Vec<String>> {
    let symbols = LATEX_SYMBOLS
        .iter()
        .find(|(command, _)| *command == raw)
        .map(|(_, symbols)| *symbols)?;
    let mut result: Vec<String> = symbols.iter().map(|s| s.to_string()).collect();
    result.push(raw.to_owned());
    Some(result)
}

// ---------------------------------------------------------------------------
// ダイス 2d6
// ---------------------------------------------------------------------------

fn dice_shape(raw: &str) -> Option<(u32, u32)> {
    let (count, faces) = raw.split_once(['d', 'D'])?;
    if count.is_empty()
        || count.len() > 3
        || faces.is_empty()
        || faces.len() > 5
        || !count.bytes().all(|b| b.is_ascii_digit())
        || !faces.bytes().all(|b| b.is_ascii_digit())
        || count.starts_with('0')
        || faces.starts_with('0')
    {
        return None;
    }
    let count: u32 = count.parse().ok()?;
    let faces: u32 = faces.parse().ok()?;
    // 個数と面数の上限: 合計が収まり、内訳が一覧で読める長さにする。
    (count <= 100 && faces <= 10000).then_some((count, faces))
}

fn dice_roll_with(raw: &str, roll: &mut dyn FnMut(u32) -> u32) -> Option<Vec<String>> {
    let (count, faces) = dice_shape(raw)?;
    let rolls: Vec<u32> = (0..count).map(|_| roll(faces)).collect();
    let total: u32 = rolls.iter().sum();
    let detail = if count == 1 {
        format!("{raw} = {total}")
    } else {
        format!(
            "{raw} = {} = {total}",
            rolls
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(" + ")
        )
    };
    Some(vec![total.to_string(), detail])
}

pub fn dice_candidates(raw: &str) -> Option<Vec<String>> {
    dice_roll_with(raw, &mut |faces| random_below(faces) + 1)
}

// ---------------------------------------------------------------------------
// 音名 ⇔ 周波数 440hz → A4、C6 → 1046.50Hz
// ---------------------------------------------------------------------------

pub fn pitch_candidate(raw: &str) -> Option<String> {
    let text: String = raw
        .chars()
        .map(|c| match c {
            '０'..='９' => char::from_u32(c as u32 - '０' as u32 + '0' as u32).unwrap(),
            'Ａ'..='Ｚ' => char::from_u32(c as u32 - 'Ａ' as u32 + 'A' as u32).unwrap(),
            'ａ'..='ｚ' => char::from_u32(c as u32 - 'ａ' as u32 + 'a' as u32).unwrap(),
            '．' => '.',
            _ => c,
        })
        .collect();
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    if let Some(frequency) = text
        .strip_suffix("hz")
        .or_else(|| text.strip_suffix("Hz"))
        .or_else(|| text.strip_suffix("HZ"))
        .or_else(|| text.strip_suffix("hZ"))
    {
        let (whole, fraction) = frequency
            .split_once('.')
            .map_or((frequency, None), |(a, b)| (a, Some(b)));
        if whole.is_empty()
            || whole.len() > 5
            || !whole.bytes().all(|b| b.is_ascii_digit())
            || fraction.is_some_and(|f| {
                f.is_empty() || f.len() > 3 || !f.bytes().all(|b| b.is_ascii_digit())
            })
        {
            return None;
        }
        let hz: f64 = frequency.parse().ok()?;
        if hz <= 0.0 {
            return None;
        }
        let number = (69.0 + 12.0 * (hz / 440.0).log2()).round() as i32;
        return (0..=127)
            .contains(&number)
            .then(|| format!("{}{}", NAMES[(number % 12) as usize], number / 12 - 1));
    }
    let mut chars = text.chars();
    let semitone = match chars.next()?.to_ascii_uppercase() {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    let rest: String = chars.collect();
    let (accidental, octave) = match rest.strip_prefix(['#', '♯']) {
        Some(rest) => (1, rest),
        None => match rest.strip_prefix(['b', 'B', '♭']) {
            Some(rest) => (-1, rest),
            None => (0, rest.as_str()),
        },
    };
    if octave.is_empty()
        || octave.len() > 2
        || !octave
            .strip_prefix('-')
            .unwrap_or(octave)
            .bytes()
            .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let number = (octave.parse::<i32>().ok()? + 1) * 12 + semitone + accidental;
    if !(0..=127).contains(&number) {
        return None;
    }
    let hz = (440.0 * 2f64.powf((number - 69) as f64 / 12.0) * 100.0).round() / 100.0;
    Some(if hz == hz.floor() {
        format!("{hz:.0}Hz")
    } else {
        format!("{hz:.2}Hz")
    })
}

// ---------------------------------------------------------------------------
// 時刻範囲 14:35-15:10 → 所要時間
// ---------------------------------------------------------------------------

pub fn time_range_candidates(raw: &str) -> Option<Vec<String>> {
    // コロンがない時刻は 4 桁に限る。1-2 など短い式や番号には出さない。
    let parse_side = |text: &str| -> Option<(u32, u32)> {
        if let Some((hour, minute)) = text.split_once(':') {
            if hour.is_empty()
                || hour.len() > 2
                || minute.len() != 2
                || !hour.bytes().all(|b| b.is_ascii_digit())
                || !minute.bytes().all(|b| b.is_ascii_digit())
            {
                return None;
            }
            Some((hour.parse().ok()?, minute.parse().ok()?))
        } else {
            if text.len() != 4 || !text.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            Some((text[..2].parse().ok()?, text[2..].parse().ok()?))
        }
    };
    let separator = raw.find(['-', '~', '〜', '～'])?;
    let (start, from) = parse_side(&raw[..separator])?;
    let (end, to) =
        parse_side(&raw[separator + raw[separator..].chars().next().unwrap().len_utf8()..])?;
    // 翌日の 0:00 を 24:00 とも書けるのは終了時刻だけ。
    if start > 23 || from > 59 || end > 24 || to > 59 || (end == 24 && to != 0) {
        return None;
    }
    let mut elapsed = (end as i32 - start as i32) * 60 + to as i32 - from as i32;
    if elapsed == 0 {
        return None;
    }
    if elapsed < 0 {
        elapsed += 24 * 60;
    }
    let duration = if elapsed < 60 {
        format!("{elapsed}分")
    } else if elapsed % 60 == 0 {
        format!("{}時間", elapsed / 60)
    } else {
        format!("{}時間{}分", elapsed / 60, elapsed % 60)
    };
    let wave = format!("{start}:{from:02}〜{end}:{to:02}");
    let arrow = format!("{start}:{from:02}→{end}:{to:02}");
    Some(vec![
        raw.to_owned(),
        format!("{wave} ({duration})"),
        format!("{arrow} ({duration})"),
        wave,
        arrow,
        duration,
        crate::kana::fullwidth(raw),
    ])
}

// ---------------------------------------------------------------------------
// おみくじ (日付だけで決まる。午前 4 時に変わる)
// ---------------------------------------------------------------------------

pub fn omikuji(now: NaiveDateTime) -> String {
    // 運勢は、良いものほど多く入れて出やすくする (凶は 1/16)
    const FORTUNES: [&str; 16] = [
        "大吉",
        "大吉",
        "中吉",
        "中吉",
        "中吉",
        "小吉",
        "小吉",
        "小吉",
        "吉",
        "吉",
        "吉",
        "末吉",
        "末吉",
        "半吉",
        "末小吉",
        "凶",
    ];
    const MESSAGES: [&str; 16] = [
        "打ったとおりに変換される日。迷わず長い文を書こう",
        "英語と日本語の切り替えが冴える日。カタカナ語も怖くない",
        "誤変換が少ない日。送る前の見直しは軽めで大丈夫",
        "言葉がすらすら出る日。下書きを一気に書き上げよう",
        "思わぬ候補に出会う日。Space をもう一回押してみよう",
        "Backspace の回数が減る日。指が軽い",
        "いつもの言い回しを変えてみると吉。新しい語を辞書に",
        "短く書くほど伝わる日。一文を短く切ろう",
        "返信は早めが吉。打ちかけのメッセージを片付けよう",
        "読み返すと良いことがある日。確定の前にひと呼吸",
        "同音異義語に注意。候補をよく見て選ぼう",
        "コードを書くと捗る日。コメントは日本語で丁寧に",
        "絵文字が効く日。かたい文に 1 つ添えてみよう",
        "久しぶりの人に連絡すると吉",
        "ローマ字の打ち間違いに注意。nn を忘れずに",
        "敬語が冴える日。大事なメールは今日のうちに",
    ];
    const LUCKY_KEYS: [&str; 12] = [
        "Space",
        "Enter",
        "Tab",
        "Esc",
        "F6",
        "F7",
        "F8",
        "F9",
        "F10",
        "Backspace",
        "変換",
        "無変換",
    ];
    let day = (now - chrono::Duration::hours(4)).date().num_days_from_ce() as u64 - 1;
    // 日付の番号を混ぜて、運勢・言葉・キーを別の桁から選ぶ。
    let mut hash = (day + 1).wrapping_mul(0x9E3779B97F4A7C15);
    hash ^= hash >> 29;
    format!(
        "【{}】{}。ラッキーキー: {}",
        FORTUNES[(hash % 16) as usize],
        MESSAGES[(hash / 16 % 16) as usize],
        LUCKY_KEYS[(hash / 256 % 12) as usize]
    )
}

// ---------------------------------------------------------------------------
// 六曜。旧暦の月と日の和を 6 で割った余りで決まる (旧暦の元日は先勝)。
// 旧暦は朔 (新月) の日を月の 1 日とし、冬至を含む月を 11 月、
// 中気 (太陽黄経が 30 度の倍数になる日) を含まない月を前月の閏月とする。
// 朔と中気の時刻は天文計算 (Meeus の近似式) で求める。
// ---------------------------------------------------------------------------

const EPOCH: (i32, u32, u32) = (2000, 1, 1);

fn epoch_date() -> NaiveDate {
    NaiveDate::from_ymd_opt(EPOCH.0, EPOCH.1, EPOCH.2).unwrap()
}

/// 朔のユリウス日 (TT)。k は 2000 年 1 月 6 日の朔を 0 とする朔望月の番号。
fn new_moon_jd(k: i64) -> f64 {
    let k = k as f64;
    let t = k / 1236.85;
    let jde = 2451550.09766 + 29.530588861 * k + 0.00015437 * t * t - 0.000000150 * t.powi(3)
        + 0.00000000073 * t.powi(4);
    let e = 1.0 - 0.002516 * t - 0.0000074 * t * t;
    let m = (2.5534 + 29.10535670 * k - 0.0000014 * t * t - 0.00000011 * t.powi(3))
        .rem_euclid(360.0)
        .to_radians();
    let mp = (201.5643 + 385.81693528 * k + 0.0107582 * t * t + 0.00001238 * t.powi(3)
        - 0.000000058 * t.powi(4))
    .rem_euclid(360.0)
    .to_radians();
    let f = (160.7108 + 390.67050284 * k - 0.0016118 * t * t - 0.00000227 * t.powi(3)
        + 0.000000011 * t.powi(4))
    .rem_euclid(360.0)
    .to_radians();
    let omega = (124.7746 - 1.56375588 * k + 0.0020672 * t * t + 0.00000215 * t.powi(3))
        .rem_euclid(360.0)
        .to_radians();
    jde + (-0.40720 * mp.sin()
        + 0.17241 * e * m.sin()
        + 0.01608 * (2.0 * mp).sin()
        + 0.01039 * (2.0 * f).sin()
        + 0.00739 * e * (mp - m).sin()
        - 0.00514 * e * (mp + m).sin()
        + 0.00208 * e * e * (2.0 * m).sin()
        - 0.00111 * (mp - 2.0 * f).sin()
        - 0.00057 * (mp + 2.0 * f).sin()
        + 0.00056 * e * (2.0 * mp + m).sin()
        - 0.00042 * (3.0 * mp).sin()
        + 0.00042 * e * (m + 2.0 * f).sin()
        + 0.00038 * e * (m - 2.0 * f).sin()
        - 0.00024 * e * (2.0 * mp - m).sin()
        - 0.00017 * omega.sin()
        - 0.00007 * (mp + 2.0 * m).sin()
        + 0.00004 * (2.0 * mp - 2.0 * f).sin()
        + 0.00004 * (3.0 * m).sin()
        + 0.00003 * (mp + m - 2.0 * f).sin()
        + 0.00003 * (2.0 * mp + 2.0 * f).sin()
        - 0.00003 * (mp + m + 2.0 * f).sin()
        + 0.00003 * (mp - m + 2.0 * f).sin()
        - 0.00002 * (mp - m - 2.0 * f).sin()
        - 0.00002 * (3.0 * mp + m).sin()
        + 0.00002 * (4.0 * mp).sin())
}

/// 太陽の視黄経 (度)。
fn sun_longitude(jd: f64) -> f64 {
    let t = (jd - 2451545.0) / 36525.0;
    let l0 = (280.46646 + t * (36000.76983 + 0.0003032 * t)).rem_euclid(360.0);
    let m = (357.52911 + t * (35999.05029 - 0.0001537 * t))
        .rem_euclid(360.0)
        .to_radians();
    let c = (1.914602 - t * (0.004817 + 0.000014 * t)) * m.sin()
        + (0.019993 - 0.000101 * t) * (2.0 * m).sin()
        + 0.000289 * (3.0 * m).sin();
    let omega = (125.04 - 1934.136 * t).to_radians();
    (l0 + c - 0.00569 - 0.00478 * omega.sin()).rem_euclid(360.0)
}

/// ユリウス日の瞬間を含む日本時間の日付。
fn jd_date_jst(jd: f64) -> NaiveDate {
    let days = jd - 2451545.0 + 0.5 + 9.0 / 24.0;
    epoch_date() + chrono::Duration::days(days.floor() as i64)
}

/// 日本時間の 0 時のユリウス日。
fn jd_at_jst_midnight(date: NaiveDate) -> f64 {
    2451545.0 + (date - epoch_date()).num_days() as f64 - 0.5 - 9.0 / 24.0
}

/// 太陽黄経が target (度) になる瞬間を、guess の近くで二分法で求める。
fn longitude_crossing(target: f64, guess: f64) -> f64 {
    let diff = |jd: f64| (sun_longitude(jd) - target + 180.0).rem_euclid(360.0) - 180.0;
    let (mut lo, mut hi) = (guess - 20.0, guess + 20.0);
    for _ in 0..60 {
        let mid = (lo + hi) / 2.0;
        if diff(mid) < 0.0 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (lo + hi) / 2.0
}

/// 旧暦の (月, 日)。閏月は直前の月と同じ月番号で返す。
pub fn lunisolar_month_day(date: NaiveDate) -> Option<(u32, u32)> {
    if !(1900..=2100).contains(&date.year()) {
        return None;
    }
    // date の前後 16 か月分の朔の日 (月の 1 日) を集める。
    let k0 = ((date - NaiveDate::from_ymd_opt(2000, 1, 6).unwrap()).num_days() as f64
        / 29.530588861)
        .round() as i64;
    let mut starts: Vec<NaiveDate> = (k0 - 16..=k0 + 16)
        .map(|k| jd_date_jst(new_moon_jd(k)))
        .collect();
    starts.sort();
    starts.dedup();
    let month_index = |day: NaiveDate| starts.iter().rposition(|start| *start <= day);
    // 前年の冬至を含む月が 11 月。次の冬至までの月数が 13 なら、
    // 中気を含まない最初の月が閏月。
    let solstice = |year: i32| {
        let guess = jd_at_jst_midnight(NaiveDate::from_ymd_opt(year, 12, 21).unwrap());
        jd_date_jst(longitude_crossing(270.0, guess))
    };
    let solstice_index = month_index(solstice(date.year() - 1))?;
    let next_solstice_index = month_index(solstice(date.year()));
    let leap_index = match next_solstice_index {
        Some(next) if next - solstice_index == 13 => (solstice_index + 1..next).find(|&index| {
            let start_jd = jd_at_jst_midnight(starts[index]);
            let next_jd = jd_at_jst_midnight(starts[index + 1]);
            let target = ((sun_longitude(start_jd) / 30.0).floor() + 1.0) * 30.0 % 360.0;
            let crossing = longitude_crossing(target, start_jd + 15.0);
            !(start_jd <= crossing && crossing < next_jd)
        }),
        _ => None,
    };
    let index = month_index(date)?;
    if index < solstice_index {
        return None;
    }
    let mut month = 11u32;
    for i in solstice_index + 1..=index {
        if Some(i) != leap_index {
            month = month % 12 + 1;
        }
    }
    Some((month, (date - starts[index]).num_days() as u32 + 1))
}

pub fn rokuyo(date: NaiveDate) -> Option<&'static str> {
    let (month, day) = lunisolar_month_day(date)?;
    Some(match (month + day) % 6 {
        0 => "大安",
        1 => "赤口",
        2 => "先勝",
        3 => "友引",
        4 => "先負",
        _ => "仏滅",
    })
}

/// 日付候補の末尾に足す六曜付き表記 (2026年11月10日(大安))。
pub fn rokuyo_candidate(date: NaiveDate) -> Option<String> {
    rokuyo(date).map(|name| {
        format!(
            "{}年{}月{}日({name})",
            date.year(),
            date.month(),
            date.day()
        )
    })
}

// ---------------------------------------------------------------------------
// 打った英字の全体が対象の便利変換
// ---------------------------------------------------------------------------

/// 関数記法 (名前(引数)) を分ける。名前は英字だけ。
fn split_function(raw: &str) -> Option<(String, &str)> {
    let trimmed = raw.trim();
    let open = trimmed.find('(')?;
    if open == 0
        || !trimmed.ends_with(')')
        || !trimmed[..open].bytes().all(|b| b.is_ascii_alphabetic())
    {
        return None;
    }
    Some((
        trimmed[..open].to_ascii_lowercase(),
        trimmed[open + 1..trimmed.len() - 1].trim(),
    ))
}

/// 打った英字の全体が便利変換の対象なら候補を返す。
/// 関数記法・LaTeX は打ったままを最後に残し、ダイス・音名・裸の uuid は
/// 打ったままを先頭に残す (本家の Append / Replace の並び)。
pub fn raw_candidates(raw: &str, now: NaiveDateTime, timezone: &str) -> Option<Vec<String>> {
    if let Some((name, args)) = split_function(raw) {
        let candidates = color_function(&name, args)
            .or_else(|| uuid_function(&name, args, now, timezone))
            .or_else(|| timestamp_function(&name, args, now, timezone))?;
        let mut candidates = candidates;
        if !candidates.iter().any(|c| c == raw) {
            candidates.push(raw.to_owned());
        }
        return Some(candidates);
    }
    if let Some(candidates) = latex_candidates(raw) {
        return Some(candidates);
    }
    if matches!(raw.to_ascii_lowercase().as_str(), "uuid" | "guid") {
        let millis = local_offset(now, timezone).timestamp_millis();
        let mut candidates = vec![raw.to_owned()];
        candidates.extend(uuid_candidates("", millis)?);
        return Some(candidates);
    }
    if let Some(candidates) = dice_candidates(raw) {
        let mut result = vec![raw.to_owned()];
        result.extend(candidates);
        return Some(result);
    }
    if let Some(candidate) = pitch_candidate(raw) {
        return Some(vec![raw.to_owned(), candidate]);
    }
    time_range_candidates(raw)
}

/// 打った英字の全体が便利変換の対象か。Space・Tab で英語として確定せず、
/// 変換を始めるかどうかの判定に使う。
pub fn is_utility_raw(raw: &str, now: NaiveDateTime, timezone: &str) -> bool {
    matches_raw_shape(raw, now, timezone) || pitch_candidate(raw).is_some()
}

/// 学習してはいけない候補かどうかを、乱数を振らずに形だけで判定する。
pub fn matches_raw_shape(raw: &str, now: NaiveDateTime, timezone: &str) -> bool {
    if let Some((name, args)) = split_function(raw) {
        return color_function(&name, args).is_some()
            || (matches!(name.as_str(), "uuid" | "guid")
                && matches!(
                    crate::number_candidates::half_digits(args.trim())
                        .to_ascii_lowercase()
                        .as_str(),
                    "" | "v4" | "v7" | "n"
                ))
            || timestamp_function(&name, args, now, timezone).is_some();
    }
    // 音名 ⇔ 周波数は決まった変換なので学習してよい (本家も Learnable)。
    latex_candidates(raw).is_some()
        || matches!(raw.to_ascii_lowercase().as_str(), "uuid" | "guid")
        || dice_shape(raw).is_some()
        || time_range_candidates(raw).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 11, 10)
            .unwrap()
            .and_hms_opt(20, 5, 0)
            .unwrap()
    }

    #[test]
    fn color_functions_convert_between_hex_rgb_hsl() {
        assert_eq!(
            color_function("hex", "dadada").unwrap(),
            [
                "#dadada",
                "#DADADA",
                "rgb(218, 218, 218)",
                "hsl(0, 0%, 85%)"
            ]
        );
        assert_eq!(
            color_function("hex", "000000").unwrap(),
            ["#000000", "rgb(0, 0, 0)", "hsl(0, 0%, 0%)"]
        );
        assert_eq!(
            color_function("hex", "f00").unwrap(),
            [
                "#f00",
                "#ff0000",
                "#FF0000",
                "rgb(255, 0, 0)",
                "hsl(0, 100%, 50%)"
            ]
        );
        assert_eq!(
            color_function("hex", "f008").unwrap(),
            [
                "#f008",
                "#ff000088",
                "#FF000088",
                "rgba(255, 0, 0, 0.533)",
                "hsla(0, 100%, 50%, 0.533)"
            ]
        );
        assert_eq!(
            color_function("rgb", "59,130,246").unwrap(),
            [
                "#3b82f6",
                "#3B82F6",
                "rgb(59, 130, 246)",
                "hsl(217, 91%, 60%)"
            ]
        );
        assert_eq!(
            color_function("hsl", "217,91%,60%").unwrap(),
            [
                "#3c83f6",
                "#3C83F6",
                "rgb(60, 131, 246)",
                "hsl(217, 91%, 60%)"
            ]
        );
        assert_eq!(
            color_function("rgba", "255,0,0,0.5").unwrap(),
            [
                "#ff000080",
                "#FF000080",
                "rgba(255, 0, 0, 0.5)",
                "hsla(0, 100%, 50%, 0.5)"
            ]
        );
        assert_eq!(color_function("rgb", "256,0,0"), None);
        assert_eq!(color_function("hex", "12345"), None);
        assert_eq!(color_function("rgb", "akamidoriao"), None);
    }

    #[test]
    fn timestamp_functions_convert_unix_and_iso() {
        // 2026-11-10T20:05:00+09:00 = 1794308700
        let candidates =
            timestamp_function("unix", "2026-11-10T20:05:00+09:00", now(), "Asia/Tokyo").unwrap();
        assert_eq!(
            candidates,
            [
                "1794308700",
                "1794308700000",
                "2026-11-10T20:05:00+09:00",
                "2026-11-10T11:05:00Z",
                "2026-11-10 20:05:00"
            ]
        );
        // 数字を渡したら ISO が先
        let candidates = timestamp_function("iso", "1794308700", now(), "Asia/Tokyo").unwrap();
        assert_eq!(candidates[0], "2026-11-10T20:05:00+09:00");
        assert_eq!(candidates[2], "1794308700");
        // ミリ秒・マイクロ秒・ナノ秒は桁数で区別する
        assert_eq!(
            timestamp_function("iso", "1794308700123", now(), "Asia/Tokyo").unwrap()[0],
            "2026-11-10T20:05:00.123+09:00"
        );
        assert_eq!(
            timestamp_function("iso", "1794308700123456789", now(), "Asia/Tokyo").unwrap()[0],
            "2026-11-10T20:05:00.1234567+09:00"
        );
        // カンマ区切りの小数秒と 9 桁ナノ秒
        assert_eq!(
            timestamp_function(
                "unix",
                "2026-11-10T20:05:00,123456789+09:00",
                now(),
                "Asia/Tokyo"
            )
            .unwrap()[0],
            "1794308700"
        );
        // 日付だけ・today
        assert_eq!(
            timestamp_function("unix", "20261110", now(), "Asia/Tokyo").unwrap()[2],
            "2026-11-10T00:00:00+09:00"
        );
        assert_eq!(
            timestamp_function("iso", "today", now(), "Asia/Tokyo").unwrap()[0],
            "2026-11-10T00:00:00+09:00"
        );
        assert_eq!(
            timestamp_function("epoch", "now", now(), "Asia/Tokyo").unwrap()[0],
            "1794308700"
        );
        assert_eq!(
            timestamp_function("unix", "hello", now(), "Asia/Tokyo"),
            None
        );
        assert_eq!(
            timestamp_reading(now(), "Asia/Tokyo")[0],
            "2026-11-10T20:05:00+09:00"
        );
    }

    #[test]
    fn uuid_candidates_have_version_and_variant_bits() {
        let mut fill = |buffer: &mut [u8]| buffer.fill(0xab);
        let candidates = uuid_candidates_with("", 1794308700000, &mut fill).unwrap();
        assert_eq!(candidates[0], "abababab-abab-4bab-abab-abababababab");
        assert!(
            candidates[1].starts_with("01a1c521-f760-7"),
            "{}",
            candidates[1]
        );
        assert_eq!(&candidates[1][14..15], "7");
        assert_eq!(candidates[2], candidates[0].to_ascii_uppercase());
        assert_eq!(candidates[3], candidates[0].replace('-', ""));
        let v7 = uuid_candidates_with("v7", 1794308700000, &mut fill).unwrap();
        assert_eq!(&v7[0][14..15], "7");
        let compact = uuid_candidates_with("n", 1794308700000, &mut fill).unwrap();
        assert_eq!(compact[0].len(), 32);
        assert_eq!(uuid_candidates_with("v5", 0, &mut fill), None);
        // 実際の乱数でも形が合う
        let generated = uuid_candidates("", 1794308700000).unwrap();
        assert_eq!(generated[0].len(), 36);
        assert_eq!(&generated[0][14..15], "4");
        assert_eq!(&generated[1][14..15], "7");
    }

    #[test]
    fn latex_dice_pitch_and_time_range() {
        assert_eq!(latex_candidates("\\alpha").unwrap(), ["α", "\\alpha"]);
        assert_eq!(latex_candidates("\\sum").unwrap(), ["∑", "\\sum"]);
        assert_eq!(latex_candidates("\\le").unwrap(), ["≤", "≦", "\\le"]);
        assert_eq!(latex_candidates("\\unknown"), None);

        let mut rolls = [4, 5].into_iter();
        assert_eq!(
            dice_roll_with("2d6", &mut |_| rolls.next().unwrap()).unwrap(),
            ["9", "2d6 = 4 + 5 = 9"]
        );
        assert_eq!(
            dice_roll_with("1D100", &mut |_| 42).unwrap(),
            ["42", "1D100 = 42"]
        );
        for raw in ["0d6", "1d0", "101d6", "1d10001", "d6", "2d", "2d6+3", "2x6"] {
            assert_eq!(dice_shape(raw), None, "{raw}");
        }

        assert_eq!(pitch_candidate("440hz").as_deref(), Some("A4"));
        assert_eq!(pitch_candidate("A4").as_deref(), Some("440Hz"));
        assert_eq!(pitch_candidate("C6").as_deref(), Some("1046.50Hz"));
        assert_eq!(pitch_candidate("c#4").as_deref(), Some("277.18Hz"));
        assert_eq!(pitch_candidate("1046.5hz").as_deref(), Some("C6"));
        assert_eq!(pitch_candidate("hello"), None);

        let candidates = time_range_candidates("14:35-15:10").unwrap();
        assert_eq!(candidates[0], "14:35-15:10");
        for expected in [
            "14:35〜15:10 (35分)",
            "14:35→15:10 (35分)",
            "14:35〜15:10",
            "35分",
        ] {
            assert!(candidates.iter().any(|c| c == expected), "{expected}");
        }
        assert!(time_range_candidates("1435~1510")
            .unwrap()
            .contains(&"35分".to_owned()));
        assert!(time_range_candidates("9:05~10:30")
            .unwrap()
            .contains(&"1時間25分".to_owned()));
        assert!(time_range_candidates("23:30-0:15")
            .unwrap()
            .contains(&"45分".to_owned()));
        assert!(time_range_candidates("23:00-24:00")
            .unwrap()
            .contains(&"1時間".to_owned()));
        for raw in [
            "25:00-1:00",
            "14:99-15:00",
            "10:00-10:00",
            "23:00-24:01",
            "1-2",
        ] {
            assert_eq!(time_range_candidates(raw), None, "{raw}");
        }
    }

    #[test]
    fn omikuji_changes_at_4am() {
        let evening = omikuji(
            NaiveDate::from_ymd_opt(2026, 12, 11)
                .unwrap()
                .and_hms_opt(4, 0, 0)
                .unwrap(),
        );
        assert_eq!(
            evening,
            omikuji(
                NaiveDate::from_ymd_opt(2026, 12, 12)
                    .unwrap()
                    .and_hms_opt(3, 59, 0)
                    .unwrap()
            )
        );
        assert!(evening.starts_with('【'));
        assert!(evening.contains("ラッキーキー: "));
    }

    #[test]
    fn variant_kanji_and_elements_come_from_dictionaries() {
        // 異体字 (domain-variant-kanji.txt) と元素名 (chemical-elements.txt) は
        // 辞書の取り込みで候補に出る。
        let dictionary = crate::dictionary::Dictionary::bundled();
        let candidates = dictionary.candidates("むずかしいほうのさいとう", "Asia/Tokyo");
        assert!(candidates.contains(&"齋藤".to_owned()), "{candidates:?}");
        assert!(candidates.contains(&"齊藤".to_owned()), "{candidates:?}");
        let candidates = dictionary.candidates("すいそ", "Asia/Tokyo");
        assert!(candidates.contains(&"H".to_owned()), "{candidates:?}");
        assert!(
            candidates.contains(&"H (AW=1.0080)".to_owned()),
            "{candidates:?}"
        );
    }

    #[test]
    fn rokuyo_matches_lunisolar_calendar() {
        let date = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
        // 旧暦の元日は先勝
        assert_eq!(lunisolar_month_day(date(2026, 2, 17)), Some((1, 1)));
        assert_eq!(rokuyo(date(2026, 2, 17)), Some("先勝"));
        assert_eq!(lunisolar_month_day(date(2025, 1, 29)), Some((1, 1)));
        assert_eq!(lunisolar_month_day(date(2024, 2, 10)), Some((1, 1)));
        // 閏月は直前の月と同じ番号 (2025 年は閏 6 月)
        assert_eq!(lunisolar_month_day(date(2025, 7, 25)), Some((6, 1)));
        assert_eq!(lunisolar_month_day(date(2023, 3, 22)), Some((2, 1)));
        assert_eq!(lunisolar_month_day(date(2026, 11, 10)), Some((10, 2)));
        assert_eq!(rokuyo(date(2026, 11, 10)), Some("大安"));
        assert_eq!(
            rokuyo_candidate(date(2026, 11, 10)).as_deref(),
            Some("2026年11月10日(大安)")
        );
        assert_eq!(rokuyo(date(1899, 12, 31)), None);
    }

    #[test]
    fn raw_candidates_dispatch_function_notation() {
        let candidates = raw_candidates("hex(dadada)", now(), "Asia/Tokyo").unwrap();
        assert_eq!(candidates[0], "#dadada");
        assert_eq!(candidates.last().unwrap(), "hex(dadada)");
        let candidates = raw_candidates("HEX(dadada)", now(), "Asia/Tokyo").unwrap();
        assert_eq!(candidates[0], "#dadada");
        assert_eq!(raw_candidates("myhex(dadada)", now(), "Asia/Tokyo"), None);
        assert_eq!(raw_candidates("rgb(256,0,0)", now(), "Asia/Tokyo"), None);
        let candidates = raw_candidates("uuid()", now(), "Asia/Tokyo").unwrap();
        assert_eq!(&candidates[0][14..15], "4");
        assert_eq!(&candidates[1][14..15], "7");
        let candidates = raw_candidates("uuid", now(), "Asia/Tokyo").unwrap();
        assert_eq!(candidates[0], "uuid");
        assert_eq!(&candidates[1][14..15], "4");
        assert_eq!(
            raw_candidates("\\alpha", now(), "Asia/Tokyo").unwrap(),
            ["α", "\\alpha"]
        );
        assert_eq!(
            raw_candidates("440hz", now(), "Asia/Tokyo").unwrap(),
            ["440hz", "A4"]
        );
        assert!(matches_raw_shape("hex(dadada)", now(), "Asia/Tokyo"));
        assert!(matches_raw_shape("2d6", now(), "Asia/Tokyo"));
        assert!(!matches_raw_shape("hello", now(), "Asia/Tokyo"));
    }

    #[test]
    fn session_offers_utility_candidates_on_space() {
        let type_and_space = |text: &str| {
            let mut session = crate::Session::default();
            session
                .settings
                .set("CalculatorCandidates", serde_json::json!(true))
                .unwrap();
            for c in text.chars() {
                session.key(0, c as i32, 0);
            }
            let result = session.key(32, 32, 0);
            result
                .view
                .unwrap_or_else(|| panic!("{text}: commits {:?}", result.commits))
                .candidates
        };
        let candidates = type_and_space("hex(dadada)");
        assert_eq!(candidates[0], "#dadada", "{candidates:?}");
        let candidates = type_and_space("rgb(59,130,246)");
        assert_eq!(candidates[0], "#3b82f6", "{candidates:?}");
        let candidates = type_and_space("2^10");
        assert!(candidates.contains(&"1024".to_owned()), "{candidates:?}");
        assert!(
            candidates.contains(&"2^10=1024".to_owned()),
            "{candidates:?}"
        );
        let candidates = type_and_space("uuid()");
        assert_eq!(&candidates[0][14..15], "4", "{candidates:?}");
        assert_eq!(&candidates[1][14..15], "7", "{candidates:?}");
        let candidates = type_and_space("\\alpha");
        assert_eq!(candidates[0], "α", "{candidates:?}");
        let candidates = type_and_space("1435-1510");
        assert!(candidates.contains(&"35分".to_owned()), "{candidates:?}");
        assert!(candidates.contains(&"-75".to_owned()), "{candidates:?}");
        let candidates = type_and_space("3nichigo");
        assert!(
            candidates
                .iter()
                .any(|c| c.contains("年") && c.contains("日")),
            "{candidates:?}"
        );
        let candidates = type_and_space("2026nen");
        assert!(candidates.contains(&"令和8年".to_owned()), "{candidates:?}");
        let candidates = type_and_space("440hz");
        assert!(candidates.contains(&"A4".to_owned()), "{candidates:?}");
        let candidates = type_and_space("2d6");
        assert!(
            candidates.iter().any(|c| c.starts_with("2d6 = ")),
            "{candidates:?}"
        );
        let candidates = type_and_space("omikuji");
        assert!(
            candidates.iter().any(|c| c.starts_with('【')),
            "{candidates:?}"
        );
    }
}
