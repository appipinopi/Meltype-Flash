// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Yukishiro, appipinopi
//! Number/era candidates from Meltype 1.3.0, independent of OS dictionaries.
pub fn half_digits(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '０'..='９' => char::from_u32(c as u32 - '０' as u32 + '0' as u32).unwrap(),
            '．' => '.',
            _ => c,
        })
        .collect()
}
pub fn to_era(year: u32) -> Option<String> {
    if year > 2100 {
        return None;
    }
    for (name, start) in [
        ("令和", 2019),
        ("平成", 1989),
        ("昭和", 1926),
        ("大正", 1912),
        ("明治", 1868),
    ] {
        if year >= start {
            let n = year - start + 1;
            return Some(format!(
                "{name}{}年",
                if n == 1 { "元".into() } else { n.to_string() }
            ));
        }
    }
    None
}
pub fn candidates(text: &str) -> Vec<String> {
    let half = half_digits(&text.replace(',', ""));
    if half.is_empty() || half.len() > 16 || !half.bytes().all(|b| b.is_ascii_digit()) {
        return vec![];
    }
    const DIGITS: [char; 10] = ['〇', '一', '二', '三', '四', '五', '六', '七', '八', '九'];
    const FORMAL: [char; 10] = ['零', '壱', '弐', '参', '四', '五', '六', '七', '八', '九'];
    let mut result = vec![half.bytes().map(|b| DIGITS[(b - b'0') as usize]).collect()];
    if half.len() > 1 && half.starts_with('0') {
        return result;
    }
    let value: u64 = half.parse().unwrap();
    fn render(mut v: u64, digits: &[char; 10], small: [&str; 4], omit_one: bool) -> String {
        let mut groups = vec![];
        while v > 0 {
            groups.push(v % 10000);
            v /= 10000;
        }
        let mut result = String::new();
        for i in (0..groups.len()).rev() {
            if groups[i] == 0 {
                continue;
            }
            for place in (0..4u32).rev() {
                let n = (groups[i] / 10u64.pow(place)) % 10;
                if n == 0 {
                    continue;
                }
                if !(n == 1 && place > 0 && omit_one) {
                    result.push(digits[n as usize]);
                }
                result.push_str(small[place as usize]);
            }
            result.push_str(["", "万", "億", "兆"][i]);
        }
        result
    }
    if value > 0 {
        result.push(render(value, &DIGITS, ["", "十", "百", "千"], true));
        result.push(render(value, &FORMAL, ["", "拾", "百", "千"], false));
    }
    if half.len() == 4 {
        if let Some(era) = to_era(value as u32) {
            result.push(era);
        }
    }
    let mut seen = std::collections::HashSet::new();
    result.retain(|s| seen.insert(s.clone()));
    result
}
pub fn era_to_year(reading: &str) -> Option<Vec<String>> {
    let text = half_digits(
        reading
            .strip_suffix('\n')
            .unwrap_or(reading)
            .strip_suffix("ねん")?,
    );
    for (era, start, last) in [
        ("れいわ", 2019, 2100),
        ("へいせい", 1989, 2019),
        ("しょうわ", 1926, 1989),
        ("たいしょう", 1912, 1926),
        ("めいじ", 1868, 1912),
    ] {
        if let Some(n) = text.strip_prefix(era) {
            let n = if n == "がん" {
                1
            } else {
                if n.is_empty() || n.len() > 2 || !n.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                n.parse::<u32>().ok()?
            };
            let year = start + n.saturating_sub(1);
            return (n > 0 && year <= last).then(|| vec![format!("{year}年"), year.to_string()]);
        }
    }
    None
}
/// 西暦と和暦を換算し、年だけが分かるときは誕生日の前後の年齢を出す。
/// 改元の年は前後 2 つの元号に属する (2019ねん → 令和元年・平成31年)。
pub fn era_candidates(reading: &str, current_year: i32) -> Option<Vec<String>> {
    const ERAS: [(&str, &str, i32); 5] = [
        ("めいじ", "明治", 1868),
        ("たいしょう", "大正", 1912),
        ("しょうわ", "昭和", 1926),
        ("へいせい", "平成", 1989),
        ("れいわ", "令和", 2019),
    ];
    let text = half_digits(reading.strip_suffix('\n').unwrap_or(reading));
    let body = text.strip_suffix("ねん")?;
    let (era_index, digits) = match ERAS.iter().position(|(name, _, _)| body.starts_with(name)) {
        Some(index) => (Some(index), &body[ERAS[index].0.len()..]),
        None => (None, body),
    };
    let number = if digits == "がん" {
        1
    } else {
        if digits.is_empty() || digits.len() > 4 || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        digits.parse::<i32>().ok()?
    };
    if number == 0 {
        return None;
    }
    let mut result = Vec::new();
    let year = if let Some(index) = era_index {
        let year = number + ERAS[index].2 - 1;
        if index + 1 < ERAS.len() && year > ERAS[index + 1].2 {
            return None;
        }
        result.push(format!("{year}年"));
        year
    } else {
        if digits == "がん" || number < ERAS[0].2 {
            return None;
        }
        // 年末の元号を先に出す
        for index in (0..ERAS.len()).rev() {
            let (_, name, start) = ERAS[index];
            if start <= number && (index + 1 == ERAS.len() || number <= ERAS[index + 1].2) {
                result.push(format!(
                    "{name}{}年",
                    if number == start {
                        "元".to_owned()
                    } else {
                        (number - start + 1).to_string()
                    }
                ));
            }
        }
        number
    };
    let age = current_year - year;
    if (0..=150).contains(&age) {
        result.push(if age > 0 {
            format!("今年{age}歳（{}〜{age}歳）", age - 1)
        } else {
            "今年0歳".to_owned()
        });
    }
    Some(result)
}
pub fn traditional_units(reading: &str) -> Option<Vec<String>> {
    let text = half_digits(reading.strip_suffix('\n').unwrap_or(reading));
    for (reading, unit, size, metric) in [
        ("しゃく", "尺", 100. / 3.3, "cm"),
        ("すん", "寸", 10. / 3.3, "cm"),
        ("けん", "間", 200. / 110., "m"),
        ("じょう", "丈", 100. / 33., "m"),
        ("つぼ", "坪", 400. / 121., "㎡"),
        ("ごう", "合", 180.39, "mL"),
        ("しょう", "升", 1.8039, "L"),
        ("と", "斗", 18.039, "L"),
        ("かん", "貫", 3.75, "kg"),
        ("もんめ", "匁", 3.75, "g"),
        ("きん", "斤", 600., "g"),
        ("りょう", "両", 37.5, "g"),
        // ヤード・ポンド法。ガロンは米国のガロン。ぽんど は通貨のポンドと同じ読みなので、
        // 通貨の候補と重さの候補が両方並ぶ。
        ("いんち", "in", 2.54, "cm"),
        ("ふぃーと", "ft", 30.48, "cm"),
        ("やーど", "yd", 91.44, "cm"),
        ("まいる", "mi", 1.609344, "km"),
        ("おんす", "oz", 28.349523125, "g"),
        ("ぱうんど", "lb", 0.45359237, "kg"),
        ("ぽんど", "lb", 0.45359237, "kg"),
        ("がろん", "gal", 3.785411784, "L"),
    ] {
        if let Some(n) = text.strip_suffix(reading) {
            let (whole, fraction) = n.split_once('.').map_or((n, None), |(a, b)| (a, Some(b)));
            if whole.is_empty()
                || whole.len() > 6
                || !whole.bytes().all(|b| b.is_ascii_digit())
                || fraction.is_some_and(|f| {
                    f.is_empty() || f.len() > 3 || !f.bytes().all(|b| b.is_ascii_digit())
                })
            {
                // ふぃーと の「と」のように、短い単位の読みで終わる長い単位がある。
                continue;
            }
            let value = n.parse::<f64>().ok()? * size;
            let value = if value >= 100. {
                format!("{:.0}", value.round_ties_even())
            } else {
                format!("{:.2}", (value * 100.).round_ties_even() / 100.)
                    .trim_end_matches('0')
                    .trim_end_matches('.')
                    .to_owned()
            };
            return Some(vec![format!("{n}{unit}"), format!("約{value}{metric}")]);
        }
    }
    None
}
pub fn seasonal(month: u32) -> Vec<String> {
    const TERMS: [[&str; 4]; 12] = [
        ["新春", "初春", "厳寒", "大寒"],
        ["余寒", "立春", "春寒", "梅花"],
        ["早春", "春分", "春暖", "浅春"],
        ["桜花", "陽春", "春暖", "晩春"],
        ["新緑", "薫風", "若葉", "立夏"],
        ["入梅", "梅雨", "向暑", "初夏"],
        ["盛夏", "猛暑", "大暑", "酷暑"],
        ["晩夏", "残暑", "立秋", "暮夏"],
        ["初秋", "新秋", "秋晴", "野分"],
        ["秋冷", "紅葉", "秋涼", "寒露"],
        ["晩秋", "霜降", "向寒", "初霜"],
        ["初冬", "師走", "寒冷", "歳晩"],
    ];
    if !(1..=12).contains(&month) {
        return vec![];
    }
    let mut result = vec![];
    for m in [month, (month + 10) % 12 + 1, month % 12 + 1] {
        for term in TERMS[(m - 1) as usize] {
            let word = format!("{term}の候");
            if !result.contains(&word) {
                result.push(word);
            }
        }
    }
    result.push(format!("拝啓　{}、", result[0]));
    result
}
pub fn clipboard_line(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty() && text.encode_utf16().count() <= 200 && !text.chars().any(char::is_control))
        .then(|| text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn era_candidates_convert_both_ways_and_offer_age() {
        assert_eq!(
            era_candidates("2026ねん", 2026).unwrap(),
            ["令和8年", "今年0歳"]
        );
        assert_eq!(
            era_candidates("2019ねん", 2026).unwrap(),
            ["令和元年", "平成31年", "今年7歳（6〜7歳）"]
        );
        assert_eq!(
            era_candidates("1989ねん", 2026).unwrap(),
            ["平成元年", "昭和64年", "今年37歳（36〜37歳）"]
        );
        assert_eq!(
            era_candidates("れいわ8ねん", 2026).unwrap(),
            ["2026年", "今年0歳"]
        );
        assert_eq!(
            era_candidates("へいせいがんねん", 2026).unwrap(),
            ["1989年", "今年37歳（36〜37歳）"]
        );
        assert_eq!(era_candidates("へいせい32ねん", 2026), None);
        assert_eq!(era_candidates("1867ねん", 2026), None);
        assert_eq!(era_candidates("がんねん", 2026), None);
        assert_eq!(era_candidates("2026", 2026), None);
    }

    #[test]
    fn imperial_units_convert_to_metric() {
        assert_eq!(
            traditional_units("1ふぃーと").unwrap(),
            ["1ft", "約30.48cm"]
        );
        assert_eq!(traditional_units("3まいる").unwrap(), ["3mi", "約4.83km"]);
        assert_eq!(traditional_units("1ぽんど").unwrap(), ["1lb", "約0.45kg"]);
        assert_eq!(traditional_units("2いんち").unwrap(), ["2in", "約5.08cm"]);
        assert_eq!(traditional_units("1がろん").unwrap(), ["1gal", "約3.79L"]);
        // 尺貫法の従来の候補は変わらない
        assert_eq!(traditional_units("3しゃく").unwrap(), ["3尺", "約90.91cm"]);
        assert_eq!(traditional_units("1と").unwrap(), ["1斗", "約18.04L"]);
    }
}
