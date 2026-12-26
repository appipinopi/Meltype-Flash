// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Yukishiro, appipinopi
use std::collections::BTreeMap;
use std::io;

/// ユーザー辞書の 1 語 (上流 UserWord)。品詞 (pos) は取り込んだ辞書の品詞名の
/// まま持ち、分類 (category) は登録した人が語を分けて管理するための名前で
/// 変換には使わない (空なら分類なし)。#2426・#2484。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserWord {
    pub reading: String,
    pub word: String,
    pub pos: String,
    pub category: String,
}

impl UserWord {
    /// 品詞を書いていない語の品詞。
    pub const NOUN: &'static str = "名詞";

    pub fn new(reading: String, word: String) -> Self {
        Self {
            reading,
            word,
            pos: Self::NOUN.into(),
            category: String::new(),
        }
    }
}

pub struct Import {
    pub words: Vec<(String, String)>,
    /// 品詞・分類まで保った取り込み結果 (words と同じ並び)。
    pub entries: Vec<UserWord>,
    pub skipped: usize,
    pub encoding: &'static str,
}

/// 分類・品詞に使えるか (タブ・改行・制御文字は使えない)。
pub fn valid_label(text: &str) -> bool {
    !text.contains(['\t', '\n', '\r', '\0']) && text.chars().all(|c| !c.is_control())
}

/// 分類の保存キー (読み + タブ + 単語)。
pub fn category_key(reading: &str, word: &str) -> String {
    format!("{reading}\t{word}")
}

/// 使っている分類 (名前の順、空は除く)。
pub fn categories<'a>(values: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut result: Vec<String> = values
        .filter(|category| !category.is_empty())
        .map(str::to_owned)
        .collect();
    result.sort();
    result.dedup();
    result
}

/// 分類マップへ 1 語の分類を入れる (空なら分類なしとして消す)。
pub fn set_category(map: &mut BTreeMap<String, String>, reading: &str, word: &str, category: &str) {
    let category = category.trim();
    if category.is_empty() {
        map.remove(&category_key(reading, word));
    } else {
        map.insert(category_key(reading, word), category.into());
    }
}

/// 分類マップから 1 語の分類を引く (無ければ空)。
pub fn category_of<'a>(map: &'a BTreeMap<String, String>, reading: &str, word: &str) -> &'a str {
    map.get(&category_key(reading, word))
        .map(String::as_str)
        .unwrap_or("")
}
pub fn hiragana(text: &str) -> String {
    text.chars()
        .map(|c| {
            if ('ァ'..='ヶ').contains(&c) {
                char::from_u32(c as u32 - 0x60).unwrap()
            } else {
                c
            }
        })
        .collect()
}
pub fn valid(reading: &str, word: &str) -> bool {
    !reading.is_empty()
        && reading
            .chars()
            .all(|c| ('ぁ'..='ゖ').contains(&c) || "ー・".contains(c) || c.is_ascii_alphanumeric())
        && !word.is_empty()
        && !word.contains(['\t', '\n', '\r', '\0'])
}
pub fn parse(bytes: &[u8]) -> io::Result<Import> {
    if bytes.starts_with(b"bplist") {
        return Err(io::Error::other(
            "convert binary plist to XML with plutil first",
        ));
    }
    let (text, encoding) = decode(bytes)?;
    let mut result = Import {
        words: vec![],
        entries: vec![],
        skipped: 0,
        encoding,
    };
    if text.trim_start().starts_with('<') {
        // No external DTD access; roxmltree never resolves network resources.
        let options = roxmltree::ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        };
        let document =
            roxmltree::Document::parse_with_options(&text, options).map_err(io::Error::other)?;
        let root = document.root_element();
        let array = root
            .children()
            .find(|n| n.has_tag_name("array"))
            .filter(|_| root.has_tag_name("plist"))
            .ok_or_else(|| io::Error::other("not an Apple user dictionary plist"))?;
        result.encoding = "plist";
        for item in array.children().filter(|n| n.is_element()) {
            if !item.has_tag_name("dict") {
                result.skipped += 1;
                continue;
            }
            let children: Vec<_> = item.children().filter(|n| n.is_element()).collect();
            let mut reading = "";
            let mut word = "";
            for pair in children.windows(2) {
                if pair[0].has_tag_name("key") && pair[1].has_tag_name("string") {
                    match pair[0].text().unwrap_or("") {
                        "shortcut" => reading = pair[1].text().unwrap_or(""),
                        "phrase" => word = pair[1].text().unwrap_or(""),
                        _ => {}
                    }
                }
            }
            add(&mut result, reading, word, "", "");
        }
    } else {
        for line in text
            .lines()
            .filter(|s| !s.is_empty() && !s.starts_with(['#', '!']))
        {
            // 「読み[Tab]単語」か「読み[Tab]単語[Tab]品詞」か
            // 「読み[Tab]単語[Tab]品詞[Tab]分類」(上流 userdict.txt と同じ形)。
            let mut fields = line.split('\t');
            let reading = fields.next().unwrap_or("");
            if let Some(word) = fields.next() {
                let pos = fields.next().unwrap_or("");
                let category = fields.next().unwrap_or("");
                add(&mut result, reading, word, pos, category);
            } else {
                result.skipped += 1;
            }
        }
    }
    Ok(result)
}
fn add(result: &mut Import, reading: &str, word: &str, pos: &str, category: &str) {
    let reading = hiragana(reading.trim());
    let word = word.trim();
    let pos = pos.trim();
    let category = category.trim();
    if valid(&reading, word) && valid_label(pos) && valid_label(category) {
        result.words.push((reading.clone(), word.into()));
        result.entries.push(UserWord {
            reading,
            word: word.into(),
            pos: if pos.is_empty() {
                UserWord::NOUN.into()
            } else {
                pos.into()
            },
            category: category.into(),
        });
    } else {
        result.skipped += 1;
    }
}
pub(crate) fn decode(bytes: &[u8]) -> io::Result<(String, &'static str)> {
    let utf16 = |bytes: &[u8], be: bool| -> io::Result<String> {
        if !bytes.len().is_multiple_of(2) {
            return Err(io::Error::other("odd UTF-16 byte count"));
        }
        let words: Vec<_> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| {
                if be {
                    u16::from_be_bytes([b[0], b[1]])
                } else {
                    u16::from_le_bytes([b[0], b[1]])
                }
            })
            .collect();
        String::from_utf16(&words).map_err(io::Error::other)
    };
    if bytes.starts_with(&[0xff, 0xfe]) {
        return Ok((utf16(&bytes[2..], false)?, "UTF-16"));
    }
    if bytes.starts_with(&[0xfe, 0xff]) {
        return Ok((utf16(&bytes[2..], true)?, "UTF-16 BE"));
    }
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
    if let Ok(text) = std::str::from_utf8(bytes) {
        if !text.contains('\0') {
            return Ok((text.into(), "UTF-8"));
        }
    }
    if bytes.len().is_multiple_of(2) && bytes.iter().skip(1).step_by(2).any(|b| *b == 0) {
        return Ok((utf16(bytes, false)?, "UTF-16"));
    }
    Err(io::Error::other(
        "use UTF-8 or UTF-16 (Shift_JIS is unsupported)",
    ))
}
pub fn export(words: impl Iterator<Item = (String, String)>) -> Vec<u8> {
    export_entries(words.map(|(reading, word)| UserWord::new(reading, word)))
}

/// Microsoft IME 形式で書き出す。品詞はそのまま書き、分類はこの形式に欄が
/// 無いので書かない (分類は format_userdict の形で保つ)。
pub fn export_entries(words: impl Iterator<Item = UserWord>) -> Vec<u8> {
    let mut text=String::from("!Microsoft IME Dictionary Tool\r\n!Format:WORDLIST\r\n!User Dictionary Name: Meltype\r\n\r\n");
    for entry in words {
        if valid(&entry.reading, &entry.word) && valid_label(&entry.pos) {
            let pos = if entry.pos.is_empty() {
                UserWord::NOUN
            } else {
                &entry.pos
            };
            text.push_str(&format!("{}\t{}\t{pos}\r\n", entry.reading, entry.word));
        }
    }
    let mut bytes = vec![0xff, 0xfe];
    for word in text.encode_utf16() {
        bytes.extend(word.to_le_bytes());
    }
    bytes
}

/// 上流 userdict.txt の形で書き出す。分類の無い名詞は品詞を書かず 2 列にし、
/// 分類がある語は「読み[Tab]単語[Tab]品詞[Tab]分類」の 4 列にする。
pub fn format_userdict(words: impl Iterator<Item = UserWord>) -> String {
    let mut text = String::from(
        "# Meltype ユーザー辞書: 1 行に「読み<Tab>単語」か「読み<Tab>単語<Tab>品詞」か「読み<Tab>単語<Tab>品詞<Tab>分類」(品詞が無ければ名詞)\n",
    );
    for entry in words {
        if !valid(&entry.reading, &entry.word)
            || !valid_label(&entry.pos)
            || !valid_label(&entry.category)
        {
            continue;
        }
        if !entry.category.is_empty() {
            let pos = if entry.pos.is_empty() {
                UserWord::NOUN
            } else {
                &entry.pos
            };
            text.push_str(&format!(
                "{}\t{}\t{pos}\t{}\n",
                entry.reading, entry.word, entry.category
            ));
        } else if entry.pos.is_empty() || entry.pos == UserWord::NOUN {
            text.push_str(&format!("{}\t{}\n", entry.reading, entry.word));
        } else {
            text.push_str(&format!(
                "{}\t{}\t{}\n",
                entry.reading, entry.word, entry.pos
            ));
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_keeps_pos_and_category() {
        let import = parse(
            "はし\t箸\nたべる\t食べる\t動詞一段\nめるたいぷ\tMeltype\t固有名詞\t仕事\n".as_bytes(),
        )
        .unwrap();
        assert_eq!(import.entries.len(), 3);
        assert_eq!(import.entries[0].pos, UserWord::NOUN);
        assert_eq!(import.entries[0].category, "");
        assert_eq!(import.entries[1].pos, "動詞一段");
        assert_eq!(import.entries[2].category, "仕事");
        assert_eq!(
            categories(import.entries.iter().map(|e| e.category.as_str())),
            ["仕事"]
        );
    }

    #[test]
    fn userdict_format_round_trips_category() {
        let words = vec![
            UserWord::new("はし".into(), "箸".into()),
            UserWord {
                reading: "めるたいぷ".into(),
                word: "Meltype".into(),
                pos: "固有名詞".into(),
                category: "仕事".into(),
            },
        ];
        let text = format_userdict(words.clone().into_iter());
        let import = parse(text.as_bytes()).unwrap();
        assert_eq!(import.entries, words);
    }

    #[test]
    fn category_map_set_and_clear() {
        let mut map = BTreeMap::new();
        set_category(&mut map, "はし", "箸", " 食事 ");
        assert_eq!(category_of(&map, "はし", "箸"), "食事");
        set_category(&mut map, "はし", "箸", "");
        assert_eq!(category_of(&map, "はし", "箸"), "");
        assert!(map.is_empty());
    }
}
