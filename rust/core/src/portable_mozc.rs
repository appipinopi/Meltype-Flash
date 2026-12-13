// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
use crate::{session::Clause, Session};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScoredCandidate {
    pub text: String,
    pub total_score: i64,
    pub word_cost: i64,
    pub connection_cost: i64,
    pub eos_cost: i64,
    pub segments: usize,
    pub unknown_count: usize,
    pub unknown_cost: i64,
}

pub struct KanjiDictionary {
    bytes: std::borrow::Cow<'static, [u8]>,
    dimension: usize,
    count: usize,
    records: usize,
    pool: usize,
    max_key: usize,
}

impl KanjiDictionary {
    fn u32(bytes: &[u8], offset: usize) -> usize {
        u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize
    }
    fn u16(&self, offset: usize) -> usize {
        u16::from_le_bytes(self.bytes[offset..offset + 2].try_into().unwrap()) as usize
    }
    fn text(&self, record: usize, field: usize) -> &str {
        let at = self.records + record * 24 + field;
        let start = self.pool + Self::u32(&self.bytes, at);
        let len = Self::u32(&self.bytes, at + 4);
        std::str::from_utf8(&self.bytes[start..start + len]).unwrap()
    }
    pub fn parse(bytes: Vec<u8>) -> Result<Self, String> {
        Self::from_bytes(bytes.into(), true)
    }

    /// The caller must first verify the bytes against the bundled dictionary digest.
    pub fn from_verified_package(bytes: Vec<u8>) -> Result<Self, String> {
        Self::from_bytes(bytes.into(), false)
    }

    fn from_bytes(
        bytes: std::borrow::Cow<'static, [u8]>,
        verify_records: bool,
    ) -> Result<Self, String> {
        let invalid =
            || "ChromeOS漢字辞書の形式が不正です。拡張機能を全体更新してください。".to_string();
        if bytes.len() < 20 || bytes.len() > 256 * 1024 * 1024 || &bytes[..8] != b"MTKKC001" {
            return Err(invalid());
        }
        let dimension = Self::u32(&bytes, 8);
        let count = Self::u32(&bytes, 12);
        let max_key = Self::u32(&bytes, 16);
        if dimension == 0
            || dimension > 8192
            || count == 0
            || count > 5_000_000
            || max_key == 0
            || max_key > 4096
        {
            return Err(invalid());
        }
        let records = 20 + dimension * dimension * 2;
        let pool = records + count * 24;
        if pool > bytes.len() {
            return Err(invalid());
        }
        let dictionary = Self {
            bytes,
            dimension,
            count,
            records,
            pool,
            max_key,
        };
        if !verify_records {
            return Ok(dictionary);
        }
        let bytes = dictionary.bytes.as_ref();
        for index in 0..count {
            let at = records + index * 24;
            for field in [0, 8] {
                let start = Self::u32(bytes, at + field);
                let len = Self::u32(bytes, at + field + 4);
                if len == 0
                    || start > bytes.len() - pool
                    || len > bytes.len() - pool - start
                    || std::str::from_utf8(&bytes[pool + start..pool + start + len]).is_err()
                    || field == 0 && len > max_key
                {
                    return Err(invalid());
                }
            }
            if dictionary.u16(at + 16) >= dimension
                || dictionary.u16(at + 18) >= dimension
                || index > 0 && dictionary.text(index - 1, 0) > dictionary.text(index, 0)
            {
                return Err(invalid());
            }
        }
        Ok(dictionary)
    }
    fn connection(&self, right: usize, left: usize) -> i64 {
        self.u16(20 + (right * self.dimension + left) * 2) as i64
    }
    fn matching(&self, reading: &str) -> std::ops::Range<usize> {
        let bound = |upper: bool| {
            let (mut lo, mut hi) = (0, self.count);
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                let key = self.text(mid, 0);
                if key < reading || upper && key == reading {
                    lo = mid + 1;
                } else {
                    hi = mid;
                }
            }
            lo
        };
        bound(false)..bound(true)
    }
    pub fn convert(&self, reading: &str) -> Vec<String> {
        self.convert_with_context(reading, "")
    }

    pub fn convert_with_context(&self, reading: &str, context: &str) -> Vec<String> {
        // Spaceで明示的に変換したときだけ、上限付きのビーム探索を行う。
        // 長すぎる入力は従来のCore候補を保つ。
        let boundaries: Vec<_> = reading
            .char_indices()
            .map(|(i, _)| i)
            .chain(std::iter::once(reading.len()))
            .collect();
        if boundaries.len() > 257 || reading.is_empty() {
            return vec![];
        }
        #[derive(Clone)]
        struct Path {
            cost: i64,
            right: usize,
            text: String,
        }
        fn insert(paths: &mut Vec<Path>, path: Path) {
            if let Some(index) = paths
                .iter()
                .position(|p| p.right == path.right && p.text == path.text)
            {
                if paths[index].cost <= path.cost {
                    return;
                }
                paths.remove(index);
            }
            let at = paths.partition_point(|p| p.cost <= path.cost);
            if at < 16 {
                paths.insert(at, path);
                paths.truncate(16);
            }
        }
        let initial_right = if context.is_empty() {
            0
        } else {
            // Look up the trailing particle/auxiliary in the dictionary to seed the
            // Viterbi lattice with a realistic right-context connection ID.
            const TRAILING_TOKENS: &[&str] = &[
                "から", "まで", "より", "ので", "のに", "ては", "では", "には", "とは", "は", "が",
                "を", "に", "で", "と", "も", "へ", "の", "や", "て", "た", "だ", "か", "な", "ば",
            ];
            TRAILING_TOKENS
                .iter()
                .find(|&&tok| context.ends_with(tok))
                .and_then(|&tok| {
                    self.matching(tok)
                        .into_iter()
                        .filter(|&idx| self.text(idx, 8) == tok)
                        .min_by_key(|&idx| {
                            let at = self.records + idx * 24;
                            i32::from_le_bytes(self.bytes[at + 20..at + 24].try_into().unwrap())
                        })
                        .map(|idx| self.u16(self.records + idx * 24 + 18))
                })
                .unwrap_or_else(|| {
                    // If context ends with a CJK kanji, katakana, or alphanumeric character
                    // (i.e. a content word / noun rather than punctuation), seed with a
                    // general noun right-ID so following particles/suffixes connect naturally.
                    let ends_with_content = context.chars().next_back().is_some_and(|c| {
                        matches!(
                            c,
                            '\u{4E00}'..='\u{9FFF}'
                                | '\u{3400}'..='\u{4DBF}'
                                | '\u{F900}'..='\u{FAFF}'
                                | '\u{30A0}'..='\u{30FF}'
                                | '0'..='9'
                                | '０'..='９'
                                | 'a'..='z'
                                | 'A'..='Z'
                        )
                    });
                    if ends_with_content {
                        self.matching("ひと")
                            .into_iter()
                            .filter(|&idx| self.text(idx, 8) == "人")
                            .min_by_key(|&idx| {
                                let at = self.records + idx * 24;
                                i32::from_le_bytes(self.bytes[at + 20..at + 24].try_into().unwrap())
                            })
                            .map(|idx| self.u16(self.records + idx * 24 + 18))
                            .unwrap_or(0)
                    } else {
                        0
                    }
                })
        };
        let mut paths = vec![Vec::new(); boundaries.len()];
        paths[0].push(Path {
            cost: 0,
            right: initial_right,
            text: String::new(),
        });
        for start in 0..boundaries.len() - 1 {
            let previous = std::mem::take(&mut paths[start]);
            for end in start + 1..boundaries.len() {
                let key = &reading[boundaries[start]..boundaries[end]];
                if key.len() > self.max_key {
                    break;
                }
                for index in self.matching(key) {
                    let at = self.records + index * 24;
                    let left = self.u16(at + 16);
                    let right = self.u16(at + 18);
                    let cost =
                        i32::from_le_bytes(self.bytes[at + 20..at + 24].try_into().unwrap()) as i64;
                    let text = self.text(index, 8);
                    for path in &previous {
                        let new_cost = path.cost + cost + self.connection(path.right, left);
                        if paths[end].len() == 16 && new_cost >= paths[end][15].cost {
                            continue;
                        }
                        insert(
                            &mut paths[end],
                            Path {
                                cost: new_cost,
                                right,
                                text: format!("{}{}", path.text, text),
                            },
                        );
                    }
                }
            }
            // 未登録の文字・英数字・絵文字を落とさず、既知語の前後へ残す。
            let ch_str = &reading[boundaries[start]..boundaries[start + 1]];
            let resets_conn = matches!(
                ch_str,
                "。" | "、" | "．" | "，" | "！" | "？" | "（" | "「"
            );
            for path in previous {
                insert(
                    &mut paths[start + 1],
                    Path {
                        cost: path.cost + 12000,
                        right: if resets_conn { 0 } else { path.right },
                        text: format!("{}{}", path.text, ch_str),
                    },
                );
            }
        }
        let mut final_paths = paths.pop().unwrap();
        final_paths.sort_by_key(|p| p.cost + self.connection(p.right, 0));
        let mut candidates = Vec::new();
        for path in final_paths {
            if !candidates.contains(&path.text) {
                candidates.push(path.text);
            }
            if candidates.len() == 16 {
                break;
            }
        }
        candidates
    }

    /// Diagnostic-only: identical Viterbi search to `convert_with_context`,
    /// returning the internal score breakdown for each of the top-16 candidates.
    pub fn convert_with_context_scored(
        &self,
        reading: &str,
        context: &str,
    ) -> Vec<ScoredCandidate> {
        let boundaries: Vec<_> = reading
            .char_indices()
            .map(|(i, _)| i)
            .chain(std::iter::once(reading.len()))
            .collect();
        if boundaries.len() > 257 || reading.is_empty() {
            return vec![];
        }
        #[derive(Clone)]
        struct ScoredPath {
            cost: i64,
            word_cost: i64,
            connection_cost: i64,
            segments: usize,
            unknown_count: usize,
            unknown_cost: i64,
            right: usize,
            text: String,
        }
        fn insert(paths: &mut Vec<ScoredPath>, path: ScoredPath) {
            if let Some(index) = paths
                .iter()
                .position(|p| p.right == path.right && p.text == path.text)
            {
                if paths[index].cost <= path.cost {
                    return;
                }
                paths.remove(index);
            }
            let at = paths.partition_point(|p| p.cost <= path.cost);
            if at < 16 {
                paths.insert(at, path);
                paths.truncate(16);
            }
        }
        let initial_right = if context.is_empty() {
            0
        } else {
            const TRAILING_TOKENS: &[&str] = &[
                "から", "まで", "より", "ので", "のに", "ては", "では", "には", "とは", "は", "が",
                "を", "に", "で", "と", "も", "へ", "の", "や", "て", "た", "だ", "か", "な", "ば",
            ];
            TRAILING_TOKENS
                .iter()
                .find(|&&tok| context.ends_with(tok))
                .and_then(|&tok| {
                    self.matching(tok)
                        .into_iter()
                        .filter(|&idx| self.text(idx, 8) == tok)
                        .min_by_key(|&idx| {
                            let at = self.records + idx * 24;
                            i32::from_le_bytes(self.bytes[at + 20..at + 24].try_into().unwrap())
                        })
                        .map(|idx| self.u16(self.records + idx * 24 + 18))
                })
                .unwrap_or_else(|| {
                    let ends_with_content = context.chars().next_back().is_some_and(|c| {
                        matches!(
                            c,
                            '\u{4E00}'..='\u{9FFF}'
                                | '\u{3400}'..='\u{4DBF}'
                                | '\u{F900}'..='\u{FAFF}'
                                | '\u{30A0}'..='\u{30FF}'
                                | '0'..='9'
                                | '０'..='９'
                                | 'a'..='z'
                                | 'A'..='Z'
                        )
                    });
                    if ends_with_content {
                        self.matching("ひと")
                            .into_iter()
                            .filter(|&idx| self.text(idx, 8) == "人")
                            .min_by_key(|&idx| {
                                let at = self.records + idx * 24;
                                i32::from_le_bytes(self.bytes[at + 20..at + 24].try_into().unwrap())
                            })
                            .map(|idx| self.u16(self.records + idx * 24 + 18))
                            .unwrap_or(0)
                    } else {
                        0
                    }
                })
        };
        let mut paths = vec![Vec::new(); boundaries.len()];
        paths[0].push(ScoredPath {
            cost: 0,
            word_cost: 0,
            connection_cost: 0,
            segments: 0,
            unknown_count: 0,
            unknown_cost: 0,
            right: initial_right,
            text: String::new(),
        });
        for start in 0..boundaries.len() - 1 {
            let previous = std::mem::take(&mut paths[start]);
            for end in start + 1..boundaries.len() {
                let key = &reading[boundaries[start]..boundaries[end]];
                if key.len() > self.max_key {
                    break;
                }
                for index in self.matching(key) {
                    let at = self.records + index * 24;
                    let left = self.u16(at + 16);
                    let right = self.u16(at + 18);
                    let w_cost =
                        i32::from_le_bytes(self.bytes[at + 20..at + 24].try_into().unwrap()) as i64;
                    let text = self.text(index, 8);
                    for path in &previous {
                        let conn = self.connection(path.right, left);
                        let new_cost = path.cost + w_cost + conn;
                        if paths[end].len() == 16 && new_cost >= paths[end][15].cost {
                            continue;
                        }
                        insert(
                            &mut paths[end],
                            ScoredPath {
                                cost: new_cost,
                                word_cost: path.word_cost + w_cost,
                                connection_cost: path.connection_cost + conn,
                                segments: path.segments + 1,
                                unknown_count: path.unknown_count,
                                unknown_cost: path.unknown_cost,
                                right,
                                text: format!("{}{}", path.text, text),
                            },
                        );
                    }
                }
            }
            let ch_str = &reading[boundaries[start]..boundaries[start + 1]];
            let resets_conn = matches!(
                ch_str,
                "。" | "、" | "．" | "，" | "！" | "？" | "（" | "「"
            );
            for path in previous {
                insert(
                    &mut paths[start + 1],
                    ScoredPath {
                        cost: path.cost + 12000,
                        word_cost: path.word_cost,
                        connection_cost: path.connection_cost,
                        segments: path.segments + 1,
                        unknown_count: path.unknown_count + 1,
                        unknown_cost: path.unknown_cost + 12000,
                        right: if resets_conn { 0 } else { path.right },
                        text: format!("{}{}", path.text, ch_str),
                    },
                );
            }
        }
        let mut final_paths = paths.pop().unwrap();
        final_paths.sort_by_key(|p| p.cost + self.connection(p.right, 0));
        let mut candidates = Vec::new();
        for path in final_paths {
            if !candidates
                .iter()
                .any(|c: &ScoredCandidate| c.text == path.text)
            {
                let eos_cost = self.connection(path.right, 0);
                candidates.push(ScoredCandidate {
                    text: path.text,
                    total_score: path.cost + eos_cost,
                    word_cost: path.word_cost,
                    connection_cost: path.connection_cost,
                    eos_cost,
                    segments: path.segments,
                    unknown_count: path.unknown_count,
                    unknown_cost: path.unknown_cost,
                });
            }
            if candidates.len() == 16 {
                break;
            }
        }
        candidates
    }
}

impl KanjiDictionary {
    /// Preserve English/protected runs and apply shared phrase registrations
    /// before the browser's local converter, as native converter hosts do.
    pub fn clauses(&self, session: &Session, reading: &str) -> Vec<Clause> {
        let mut clauses = Vec::new();
        let protected = crate::protection::scan(reading);
        let mut cursor = 0;
        while cursor < reading.len() {
            if let Some(span) = protected.iter().find(|span| span.start == cursor) {
                clauses.push(Clause::literal(reading[cursor..span.end].into(), false));
                cursor = span.end;
                continue;
            }
            let english = reading[cursor..]
                .chars()
                .next()
                .unwrap()
                .is_ascii_alphabetic();
            let end = reading[cursor..]
                .char_indices()
                .skip(1)
                .find(|(offset, ch)| {
                    ch.is_ascii_alphabetic() != english
                        || protected.iter().any(|span| span.start == cursor + offset)
                })
                .map_or(reading.len(), |(offset, _)| cursor + offset);
            let run = &reading[cursor..end];
            if english {
                clauses.push(Clause::literal(run.into(), true));
            } else {
                let plan = session
                    .registered_conversion_plan(run, &[])
                    .unwrap_or_else(|| vec![(run.to_owned(), None)]);
                for (part, registered) in plan {
                    let mut candidates = self.convert(&part);
                    if let Some(word) = registered {
                        candidates.insert(0, word);
                    }
                    clauses.push(Clause::new(part, candidates));
                }
            }
            cursor = end;
        }
        clauses
    }
}

#[cfg(any(target_os = "android", target_os = "ios", feature = "bundled-mozc"))]
pub fn bundled() -> &'static KanjiDictionary {
    static DICTIONARY: std::sync::OnceLock<KanjiDictionary> = std::sync::OnceLock::new();
    DICTIONARY.get_or_init(|| {
        // Built from the pinned Mozc data. Let the OS page in only the records used.
        KanjiDictionary::from_bytes(
            (&include_bytes!(concat!(env!("OUT_DIR"), "/kanji.bin"))[..]).into(),
            false,
        )
        .expect("bundled Mozc dictionary")
    })
}
