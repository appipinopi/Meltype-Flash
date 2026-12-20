// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Yukishiro, appipinopi
//! Date/clock candidates and segment joining, ported from CompositionController.
use crate::session::Clause;
use chrono::{Datelike, NaiveDate, NaiveDateTime, TimeZone, Timelike};
const DAYS: [&str; 7] = ["日", "月", "火", "水", "木", "金", "土"];
fn number(text: &str) -> Option<u32> {
    let digits: String = text
        .chars()
        .map(|c| {
            if ('０'..='９').contains(&c) {
                char::from_u32(c as u32 - '０' as u32 + '0' as u32).unwrap()
            } else {
                c
            }
        })
        .collect();
    if !(1..=2).contains(&digits.len()) || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}
#[cfg(feature = "filesystem")]
fn now_playing(directory: &std::path::Path, reading: &str) -> Option<String> {
    if reading != "なう" {
        return None;
    }
    let text = std::fs::read_to_string(directory.join("now_playing.txt")).ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn shape(reading: &str) -> Option<(bool, u32, u32)> {
    if let Some((month, day)) = reading.split_once('/') {
        return Some((true, number(month)?, number(day)?));
    }
    if let Some((month, day)) = reading.split_once('月') {
        return Some((true, number(month)?, number(day.strip_suffix('日')?)?));
    }
    if let Some((month, day)) = reading.split_once("がつ") {
        return Some((true, number(month)?, number(day.strip_suffix("にち")?)?));
    }
    if let Some((hour, minute)) = reading.split_once('じ') {
        return Some((
            false,
            number(hour)?,
            number(
                minute
                    .strip_suffix("ふん")
                    .or_else(|| minute.strip_suffix("ぷん"))?,
            )?,
        ));
    }
    None
}
pub fn typed(reading: &str, today: NaiveDate) -> Option<Vec<String>> {
    let (date, a, b) = shape(reading)?;
    if date {
        // Prefer the upcoming occurrence: this year if the date has not
        // passed, otherwise next year. Dates up to 30 days back stay in the
        // past (writing about a recent date); otherwise last year is used.
        let chosen = (today.year() - 1..=today.year() + 4).find_map(|year| {
            let day = NaiveDate::from_ymd_opt(year, a, b)?;
            (day >= today - chrono::Duration::days(30)).then_some(day)
        });
        let Some(day) = chosen else {
            return Some(vec![]);
        };
        let week = DAYS[day.weekday().num_days_from_sunday() as usize];
        let year = day.year();
        let mut values = vec![
            format!("{a}/{b}"),
            format!("{a:02}/{b:02}"),
            format!("{a}月{b}日"),
            format!("{a}/{b}({week})"),
            format!("{a}月{b}日({week})"),
            format!("{year:04}/{a:02}/{b:02}"),
            format!("{year:04}/{a:02}/{b:02}({week})"),
            format!("{year}年{a}月{b}日"),
        ];
        if let Some(rokuyo) = crate::utility_candidates::rokuyo_candidate(day) {
            values.push(rokuyo);
        }
        Some(values)
    } else if a <= 23 && b <= 59 {
        Some(vec![format!("{a}:{b:02}"), format!("{a:02}:{b:02}")])
    } else {
        Some(vec![])
    }
}
/// 「とけい」「じこく」で、設定したタイムゾーンの現在時刻を返す。
pub fn clock_candidates(reading: &str, utc: NaiveDateTime, timezone: &str) -> Vec<String> {
    if !matches!(reading, "とけい" | "じこく") {
        return vec![];
    }
    let zone: chrono_tz::Tz = timezone.parse().unwrap_or(chrono_tz::Asia::Tokyo);
    let local = zone.from_utc_datetime(&utc);
    let (hour, minute) = (local.hour(), local.minute());
    let time = format!("{hour}時{minute}分");
    vec![
        format!("{hour}:{minute:02}"),
        format!("{hour:02}:{minute:02}"),
        time.clone(),
        format!(
            "{}{h}時{minute}分",
            if hour < 12 { "午前" } else { "午後" },
            h = hour % 12
        ),
        format!("{time} ({timezone})"),
    ]
}

fn amount(text: &str) -> Option<i64> {
    let digits = crate::number_candidates::half_digits(text);
    if digits.is_empty() || digits.len() > 3 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

fn date_candidates(day: NaiveDate) -> Vec<String> {
    let week = DAYS[day.weekday().num_days_from_sunday() as usize];
    let text = format!("{}年{}月{}日", day.year(), day.month(), day.day());
    let mut values = vec![
        format!("{text}({week})"),
        text,
        format!("{:04}-{:02}-{:02}", day.year(), day.month(), day.day()),
    ];
    if let Some(rokuyo) = crate::utility_candidates::rokuyo_candidate(day) {
        values.push(rokuyo);
    }
    values
}

/// 予定の言い方 (3にちご・らいしゅうのきんようび・30ぷんご) から日付や時刻を出す。
fn relative_candidates(reading: &str, now: NaiveDateTime) -> Option<Vec<String>> {
    // 時刻のずらし (30ぷんご・2じかんはんまえ・1じかん30ぷんご)
    if let Some(body) = reading
        .strip_suffix("ご")
        .map(|body| (body, 1i64))
        .or_else(|| reading.strip_suffix("まえ").map(|body| (body, -1i64)))
    {
        let (body, direction) = body;
        // 時刻の形でなければ、日付のずらしとして下で読む (3にちご)。
        let minutes = (|| {
            if let Some(rest) = body.split_once("じかん") {
                let hours = amount(rest.0)?;
                let minutes = if rest.1.is_empty() {
                    0
                } else if rest.1 == "はん" {
                    30
                } else {
                    amount(
                        rest.1
                            .strip_suffix("ふん")
                            .or_else(|| rest.1.strip_suffix("ぷん"))?,
                    )?
                };
                Some(hours * 60 + minutes)
            } else {
                amount(
                    body.strip_suffix("ふん")
                        .or_else(|| body.strip_suffix("ぷん"))?,
                )
            }
        })();
        if let Some(minutes) = minutes {
            let time = now + chrono::Duration::minutes(minutes * direction);
            let short = format!("{:02}:{:02}", time.hour(), time.minute());
            let japanese = format!("{}時{:02}分", time.hour(), time.minute());
            return Some(if time.date() == now.date() {
                vec![short, japanese]
            } else {
                vec![
                    format!(
                        "{:04}-{:02}-{:02} {short}",
                        time.year(),
                        time.month(),
                        time.day()
                    ),
                    format!(
                        "{}年{}月{}日{japanese}",
                        time.year(),
                        time.month(),
                        time.day()
                    ),
                ]
            });
        }
    }
    let today = now.date();
    // 週の曜日 (らいしゅうのきんようび)。「来週」の週は月曜日から始まる。
    for (week_name, week_offset) in [
        ("せんしゅう", -1i64),
        ("こんしゅう", 0),
        ("さらいしゅう", 2),
        ("らいしゅう", 1),
    ] {
        if let Some(day_name) = reading
            .strip_prefix(week_name)
            .and_then(|rest| rest.strip_prefix("の"))
            .and_then(|rest| rest.strip_suffix("ようび"))
        {
            let days_from_monday = ["げつ", "か", "すい", "もく", "きん", "ど", "にち"];
            let target = days_from_monday.iter().position(|name| *name == day_name)? as i64;
            let today_index = today.weekday().num_days_from_monday() as i64;
            let day = today + chrono::Duration::days(week_offset * 7 + target - today_index);
            return Some(date_candidates(day));
        }
    }
    // 日・週・月・年のずらし (3にちご・2しゅうかんまえ・1ねんご)
    if let Some((body, direction)) = reading
        .strip_suffix("ご")
        .map(|body| (body, 1i64))
        .or_else(|| reading.strip_suffix("まえ").map(|body| (body, -1i64)))
    {
        for unit in ["しゅうかん", "っかげつ", "かげつ", "にち", "ねん"] {
            if let Some(number) = body.strip_suffix(unit) {
                let amount = amount(number)? * direction;
                let day = match unit {
                    "ねん" => {
                        let months = amount.checked_mul(12)?;
                        if months >= 0 {
                            today.checked_add_months(chrono::Months::new(months as u32))
                        } else {
                            today.checked_sub_months(chrono::Months::new((-months) as u32))
                        }
                    }
                    "かげつ" | "っかげつ" => {
                        if amount >= 0 {
                            today.checked_add_months(chrono::Months::new(amount as u32))
                        } else {
                            today.checked_sub_months(chrono::Months::new((-amount) as u32))
                        }
                    }
                    "しゅうかん" => {
                        today.checked_add_signed(chrono::Duration::days(7 * amount))
                    }
                    _ => today.checked_add_signed(chrono::Duration::days(amount)),
                }?;
                return Some(date_candidates(day));
            }
        }
        return None;
    }
    let month_end = |date: NaiveDate| {
        let first_next = if date.month() == 12 {
            NaiveDate::from_ymd_opt(date.year() + 1, 1, 1)
        } else {
            NaiveDate::from_ymd_opt(date.year(), date.month() + 1, 1)
        }?;
        Some(first_next - chrono::Duration::days(1))
    };
    let day = match reading {
        "さきおととい" => today - chrono::Duration::days(3),
        "おととい" => today - chrono::Duration::days(2),
        "きのう" => today - chrono::Duration::days(1),
        "あした" | "あす" => today + chrono::Duration::days(1),
        "あさって" => today + chrono::Duration::days(2),
        "しあさって" => today + chrono::Duration::days(3),
        "せんげつまつ" => month_end(today.checked_sub_months(chrono::Months::new(1))?)?,
        "こんげつまつ" => month_end(today)?,
        "らいげつまつ" => month_end(today.checked_add_months(chrono::Months::new(1))?)?,
        _ => return None,
    };
    Some(date_candidates(day))
}

/// 4 桁の時刻に「はつ」「ちゃく」を付けた発着時刻 (1435はつ → 14:35発)。
fn station_candidates(reading: &str) -> Option<Vec<String>> {
    let (digits, suffix) = match reading.strip_suffix("はつ") {
        Some(digits) => (digits, "発"),
        None => (reading.strip_suffix("ちゃく")?, "着"),
    };
    let digits = crate::number_candidates::half_digits(digits);
    if digits.len() != 4 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let hour: u32 = digits[..2].parse().ok()?;
    let minute: u32 = digits[2..].parse().ok()?;
    if hour > 23 || minute > 59 {
        return None;
    }
    Some(vec![
        format!("{hour}:{minute:02}{suffix}"),
        format!("{hour}時{minute:02}分{suffix}"),
    ])
}

/// ことし に今年の西暦・和暦と、今年の経過の割合・残りの日数を出す。
fn year_progress_candidates(now: NaiveDateTime) -> Vec<String> {
    let leap = now.year() % 4 == 0 && (now.year() % 100 != 0 || now.year() % 400 == 0);
    let days = if leap { 366 } else { 365 };
    let elapsed = now.ordinal() - 1;
    // 経過を実際より多く出さないように、小数第 1 位で切り捨てる。
    let percent = (elapsed as f64 * 1000.0 / days as f64).floor() / 10.0;
    let mut values = vec![format!("{}年", now.year())];
    if let Some(era) = crate::number_candidates::to_era(now.year() as u32) {
        values.push(era);
    }
    values.push(format!("今年は{percent:.1}%経過"));
    values.push(format!("今年は残り{}日", days - elapsed));
    values
}

pub fn candidates(reading: &str, now: NaiveDateTime, timezone: &str) -> Vec<String> {
    if matches!(reading, "とけい" | "じこく") {
        return clock_candidates(reading, chrono::Utc::now().naive_utc(), timezone);
    }
    if let Some(typed) = typed(reading, now.date()) {
        return typed;
    }
    if let Some(values) = relative_candidates(reading, now).or_else(|| station_candidates(reading))
    {
        return values;
    }
    let seasonal = crate::seasonal::candidates(reading, now.date());
    if !seasonal.is_empty() {
        return seasonal;
    }
    if matches!(reading, "じこう" | "じこうのあいさつ") {
        return crate::number_candidates::seasonal(now.month());
    }
    if let Some(values) = crate::number_candidates::era_candidates(reading, now.year())
        .or_else(|| crate::number_candidates::traditional_units(reading))
    {
        return values;
    }
    match reading {
        "ことし" => return year_progress_candidates(now),
        "おみくじ" => return vec![crate::utility_candidates::omikuji(now)],
        "たいむすたんぷ" | "えぽっく" => {
            return crate::utility_candidates::timestamp_reading(now, timezone)
        }
        "ゆーゆーあいでぃー" => {
            return crate::utility_candidates::uuid_reading_candidates(now, timezone)
        }
        _ => {}
    }
    let is_now = ["いま", "なう"].contains(&reading);
    if !is_now && reading != "きょう" {
        return vec![];
    }
    // Windows の設定アプリが再生中の曲名を now_playing.txt へ置く。
    #[allow(unused_mut)]
    let mut media = Vec::new();
    #[cfg(feature = "filesystem")]
    if let Some(title) = now_playing(&crate::storage::Store::default_directory(), reading) {
        media.push(title);
    }
    let (year, month, day, hour, minute) =
        (now.year(), now.month(), now.day(), now.hour(), now.minute());
    let week = DAYS[now.weekday().num_days_from_sunday() as usize];
    let date = format!("{year}年{month}月{day}日");
    let month_day = format!("{month}月{day}日");
    let slash_date = format!("{year:04}/{month:02}/{day:02}");
    let clock = format!("{hour:02}:{minute:02}");
    if !is_now {
        let mut values = vec![
            date.clone(),
            format!("{date}({week})"),
            month_day.clone(),
            format!("{month_day}({week})"),
            slash_date.clone(),
            format!("{slash_date}({week})"),
            format!("{month}/{day}({week})"),
            format!("{year:04}-{month:02}-{day:02}"),
            format!("{week}曜日"),
            format!("{year:04}{month:02}{day:02}"),
        ];
        if let Some(rokuyo) = crate::utility_candidates::rokuyo_candidate(now.date()) {
            values.push(rokuyo);
        }
        if let Some(event) = crate::seasonal::event(now.date()) {
            values.push(event.label().to_owned());
        }
        return values;
    }
    let time = format!("{hour}時{minute}分");
    let mut values = media;
    values.extend([
        clock.clone(),
        time.clone(),
        format!(
            "{}{h}時{minute}分",
            if hour < 12 { "午前" } else { "午後" },
            h = hour % 12
        ),
        format!("{date}({week}) {time}"),
        format!("{month_day}({week}) {time}"),
        format!("{date}({week}) {clock}"),
        format!("{slash_date} {clock}"),
    ]);
    values
}
pub fn is_dynamic_choice(reading: &str, text: &str) -> bool {
    // 時刻・日付・乱数で変わる候補は学習しない。普通の語 (あした → 明日、
    // ことし → 今年) は覚えるので、数字を含む候補だけを除く。
    let now = chrono::Local::now().naive_local();
    [
        "くりっぷぼーど",
        "ぺーすと",
        "くりっぷ",
        "はりつけ",
        "clip",
        "paste",
        "clip()",
        "paste()",
    ]
    .contains(&reading.to_ascii_lowercase().as_str())
        || crate::math_candidates::is_choice(reading, text)
        || ["いま", "なう", "きょう", "とけい", "じこく"].contains(&reading)
            && (text.chars().any(|c| c.is_ascii_digit()) || text.ends_with("曜日"))
        || shape(reading).is_some() && text.contains(['/', ':', '月'])
        || relative_candidates(reading, now).is_some() && text.chars().any(|c| c.is_ascii_digit())
        || station_candidates(reading).is_some() && text.contains(':')
        || crate::number_candidates::era_candidates(reading, now.year()).is_some()
            && text.chars().any(|c| c.is_ascii_digit())
        || crate::number_candidates::traditional_units(reading)
            .is_some_and(|values| values.iter().any(|value| value == text))
        || reading == "ことし" && text.chars().any(|c| c.is_ascii_digit())
        || reading == "おみくじ" && text.starts_with('【')
        || ["たいむすたんぷ", "えぽっく", "ゆーゆーあいでぃー"].contains(&reading)
            && text.chars().any(|c| c.is_ascii_digit())
        || text != reading
            && crate::utility_candidates::matches_raw_shape(reading, now, "Asia/Tokyo")
}
pub fn join(clauses: Vec<Clause>) -> Vec<Clause> {
    let mut result = Vec::new();
    let mut i = 0;
    while i < clauses.len() {
        let end = (i + 2..=clauses.len().min(i + 4)).rev().find(|end| {
            shape(
                &clauses[i..*end]
                    .iter()
                    .map(|c| c.reading.as_str())
                    .collect::<String>(),
            )
            .is_some()
        });
        if let Some(end) = end {
            let reading = clauses[i..end].iter().map(|c| c.reading.as_str()).collect();
            let text = clauses[i..end].iter().map(Clause::text).collect();
            result.push(Clause::new(reading, vec![text]));
            i = end;
        } else {
            result.push(clauses[i].clone());
            i += 1;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    #[cfg(feature = "filesystem")]
    #[test]
    fn now_playing_is_read_only_for_the_now_reading() {
        let directory =
            std::env::temp_dir().join(format!("meltype-now-playing-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&directory);
        std::fs::write(
            directory.join("now_playing.txt"),
            "曲名 - 歌手
",
        )
        .unwrap();
        assert_eq!(now_playing(&directory, "なう"), Some("曲名 - 歌手".into()));
        assert_eq!(now_playing(&directory, "いま"), None);
        assert_eq!(now_playing(&directory, "とけい"), None);
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn clock_candidates_use_the_configured_timezone() {
        let utc = NaiveDate::from_ymd_opt(2026, 1, 2)
            .unwrap()
            .and_hms_opt(3, 4, 0)
            .unwrap();
        let tokyo = clock_candidates("とけい", utc, "Asia/Tokyo");
        assert!(tokyo.contains(&"12:04".to_owned()));
        assert!(tokyo.contains(&"12時4分".to_owned()));
        let utc_values = clock_candidates("じこく", utc, "UTC");
        assert!(utc_values.contains(&"3:04".to_owned()));
        assert!(clock_candidates("きょう", utc, "UTC").is_empty());
    }

    fn tuesday() -> NaiveDateTime {
        // 2026-11-10 (火) 20:05
        NaiveDate::from_ymd_opt(2026, 11, 10)
            .unwrap()
            .and_hms_opt(20, 5, 0)
            .unwrap()
    }

    #[test]
    fn relative_dates_and_times() {
        let now = tuesday();
        assert_eq!(
            candidates("3にちご", now, "Asia/Tokyo"),
            [
                "2026年11月13日(金)",
                "2026年11月13日",
                "2026-11-13",
                "2026年11月13日(友引)"
            ]
        );
        assert_eq!(
            candidates("らいしゅうのきんようび", now, "Asia/Tokyo")[0],
            "2026年11月20日(金)"
        );
        assert_eq!(
            candidates("こんしゅうのかようび", now, "Asia/Tokyo")[0],
            "2026年11月10日(火)"
        );
        assert_eq!(
            candidates("せんしゅうのにちようび", now, "Asia/Tokyo")[0],
            "2026年11月8日(日)"
        );
        assert_eq!(
            candidates("30ぷんご", now, "Asia/Tokyo"),
            ["20:35", "20時35分"]
        );
        assert_eq!(
            candidates("2じかんはんまえ", now, "Asia/Tokyo"),
            ["17:35", "17時35分"]
        );
        assert_eq!(
            candidates("5じかんご", now, "Asia/Tokyo"),
            ["2026-11-11 01:05", "2026年11月11日1時05分"]
        );
        assert_eq!(candidates("あした", now, "Asia/Tokyo")[1], "2026年11月11日");
        assert_eq!(
            candidates("おととい", now, "Asia/Tokyo")[1],
            "2026年11月8日"
        );
        assert_eq!(
            candidates("さきおととい", now, "Asia/Tokyo")[1],
            "2026年11月7日"
        );
        assert_eq!(
            candidates("1ねんご", now, "Asia/Tokyo")[1],
            "2027年11月10日"
        );
        assert_eq!(
            candidates("3ねんまえ", now, "Asia/Tokyo")[1],
            "2023年11月10日"
        );
        assert_eq!(
            candidates("2かげつご", now, "Asia/Tokyo")[1],
            "2027年1月10日"
        );
        assert_eq!(
            candidates("こんげつまつ", now, "Asia/Tokyo")[1],
            "2026年11月30日"
        );
        assert!(candidates("3にち", now, "Asia/Tokyo").is_empty());
    }

    #[test]
    fn era_year_progress_station_and_friends() {
        let now = tuesday();
        assert_eq!(
            candidates("2026ねん", now, "Asia/Tokyo"),
            ["令和8年", "今年0歳"]
        );
        assert_eq!(
            candidates("れいわ8ねん", now, "Asia/Tokyo"),
            ["2026年", "今年0歳"]
        );
        assert_eq!(
            candidates(
                "ことし",
                NaiveDate::from_ymd_opt(2026, 12, 11)
                    .unwrap()
                    .and_hms_opt(15, 0, 0)
                    .unwrap(),
                "Asia/Tokyo"
            ),
            ["2026年", "令和8年", "今年は94.2%経過", "今年は残り21日"]
        );
        assert_eq!(
            candidates("1435はつ", now, "Asia/Tokyo"),
            ["14:35発", "14時35分発"]
        );
        assert_eq!(
            candidates("1510ちゃく", now, "Asia/Tokyo"),
            ["15:10着", "15時10分着"]
        );
        assert!(candidates("1はつ", now, "Asia/Tokyo").is_empty());
        assert_eq!(
            candidates("たいむすたんぷ", now, "Asia/Tokyo")[0],
            "2026-11-10T20:05:00+09:00"
        );
        let omikuji = candidates("おみくじ", now, "Asia/Tokyo");
        assert_eq!(omikuji.len(), 1);
        assert!(omikuji[0].starts_with('【'));
        // きょう の末尾に六曜が付く
        let today = candidates("きょう", now, "Asia/Tokyo");
        assert_eq!(today.last().unwrap(), "2026年11月10日(大安)");
    }

    #[test]
    fn dynamic_choices_are_not_learned() {
        assert!(is_dynamic_choice("あした", "2026年11月11日"));
        assert!(!is_dynamic_choice("あした", "明日"));
        assert!(is_dynamic_choice("ことし", "令和8年"));
        assert!(!is_dynamic_choice("ことし", "今年"));
        assert!(is_dynamic_choice("hex(dadada)", "#dadada"));
        assert!(is_dynamic_choice(
            "uuid()",
            "abababab-abab-4bab-abab-abababababab"
        ));
        assert!(is_dynamic_choice("3しゃく", "約90.91cm"));
    }
}
