// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
//! リアルタイム敬語変換 (#2385)。本家 `Rewriting/KeigoRule.cs` の移植。
//! 変換した後の日本語の文節の並びを、丁寧語・謙譲語・ビジネス敬語に書き換える。
//! 隣り合う2〜3文節の定型句は1文節にまとめて書き換える ([うちの, 会社] → 弊社)。
//! 語彙や変換表は同梱の keigo.txt (本家 dictionaries/tables/keigo.txt) から読み、
//! コードは読み込みと適用規則のみを持つ。
use std::collections::HashMap;
use std::sync::OnceLock;

type SuffixBuckets = HashMap<char, Vec<(String, String)>>;

#[derive(Default)]
struct Tables {
    already_keigo: Vec<String>,
    already_polite: Vec<String>,
    reading_words: HashMap<String, String>,
    respectful_readings: HashMap<String, String>,
    respectful_suffixes: SuffixBuckets,
    other_subjects: Vec<String>,
    self_subjects: Vec<String>,
    question_readings: HashMap<String, String>,
    question_suffixes: SuffixBuckets,
    tail_readings: HashMap<String, String>,
    mid_clause_suffixes: SuffixBuckets,
    respectful_mid_clause_suffixes: SuffixBuckets,
    tekurete_verbs: Vec<(String, String)>,
    gratitude_following: Vec<String>,
    in_text_replacements: Vec<(String, String, bool)>,
    particles: Vec<String>,
    reading_prefixes: HashMap<char, Vec<(String, String, bool)>>,
    tail_text_suffixes: SuffixBuckets,
    suru_or_godan_suffixes: Vec<(String, String, Option<String>)>,
    polite_adjective_endings: Vec<String>,
    non_request_te: Vec<String>,
}

fn suffix_buckets(suffixes: Vec<(String, String)>) -> SuffixBuckets {
    let mut buckets: SuffixBuckets = HashMap::new();
    for (suffix, replacement) in suffixes {
        if let Some(last) = suffix.chars().next_back() {
            buckets.entry(last).or_default().push((suffix, replacement));
        }
    }
    buckets
}

fn subject_tokens(markers: &[String]) -> Vec<String> {
    let mut tokens = Vec::new();
    for marker in markers {
        for particle in ["は", "が", "も"] {
            tokens.push(format!("{marker}{particle}"));
        }
    }
    tokens
}

fn tables() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let mut already_keigo = Vec::new();
        let mut already_polite = Vec::new();
        let mut respectful_suffixes = Vec::new();
        let mut other_subjects = Vec::new();
        let mut self_subjects = Vec::new();
        let mut question_suffixes = Vec::new();
        let mut mid_clause_suffixes = Vec::new();
        let mut respectful_mid_clause_suffixes = Vec::new();
        let mut tail_text_suffixes = Vec::new();
        let mut polite_adjectives: Vec<String> = Vec::new();
        let mut t = Tables::default();
        let mut section = "";
        for line in include_str!("keigo.txt").lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(rest) = trimmed.strip_prefix('#') {
                let header = rest.trim_start();
                if header.starts_with('[') && header.ends_with(']') {
                    section = &header[1..header.len() - 1];
                }
                continue;
            }
            let fields: Vec<&str> = line.split('\t').collect();
            let pair = |fields: &[&str]| {
                (fields.len() >= 2).then(|| (fields[0].to_owned(), fields[1].to_owned()))
            };
            match section {
                "already_keigo" => already_keigo.push(fields[0].into()),
                "already_polite" => already_polite.push(fields[0].into()),
                "particles" => t.particles.push(fields[0].into()),
                "other_subjects" => other_subjects.push(fields[0].into()),
                "self_subjects" => self_subjects.push(fields[0].into()),
                "gratitude_following" => t.gratitude_following.push(fields[0].into()),
                "polite_adjectives" => polite_adjectives.push(fields[0].into()),
                "non_request_te" => t.non_request_te.push(fields[0].into()),
                "reading_words" => {
                    if let Some((k, v)) = pair(&fields) {
                        t.reading_words.insert(k, v);
                    }
                }
                "respectful_readings" => {
                    if let Some((k, v)) = pair(&fields) {
                        t.respectful_readings.insert(k, v);
                    }
                }
                "respectful_suffixes" => respectful_suffixes.extend(pair(&fields)),
                "question_readings" => {
                    if let Some((k, v)) = pair(&fields) {
                        t.question_readings.insert(k, v);
                    }
                }
                "question_suffixes" => question_suffixes.extend(pair(&fields)),
                "tail_readings" => {
                    if let Some((k, v)) = pair(&fields) {
                        t.tail_readings.insert(k, v);
                    }
                }
                "mid_clause_suffixes" => mid_clause_suffixes.extend(pair(&fields)),
                "respectful_mid_clause_suffixes" => {
                    respectful_mid_clause_suffixes.extend(pair(&fields))
                }
                "tekurete_verbs" => t.tekurete_verbs.extend(pair(&fields)),
                "tail_text_suffixes" => tail_text_suffixes.extend(pair(&fields)),
                "reading_prefixes" if fields.len() >= 3 => {
                    if let Some(first) = fields[0].chars().next() {
                        t.reading_prefixes.entry(first).or_default().push((
                            fields[0].into(),
                            fields[1].into(),
                            fields[2] == "1",
                        ));
                    }
                }
                "in_text_replacements" if fields.len() >= 3 => {
                    t.in_text_replacements.push((
                        fields[0].into(),
                        fields[1].into(),
                        fields[2] == "1",
                    ));
                }
                "suru_or_godan_suffixes" if fields.len() >= 2 => {
                    t.suru_or_godan_suffixes.push((
                        fields[0].into(),
                        fields[1].into(),
                        fields.get(2).map(|s| s.to_string()),
                    ));
                }
                _ => {}
            }
        }
        t.already_polite = already_keigo
            .iter()
            .chain(already_polite.iter())
            .cloned()
            .collect();
        t.already_keigo = already_keigo;
        t.respectful_suffixes = suffix_buckets(respectful_suffixes);
        t.question_suffixes = suffix_buckets(question_suffixes);
        t.mid_clause_suffixes = suffix_buckets(mid_clause_suffixes);
        t.respectful_mid_clause_suffixes = suffix_buckets(respectful_mid_clause_suffixes);
        t.tail_text_suffixes = suffix_buckets(tail_text_suffixes);
        t.other_subjects = subject_tokens(&other_subjects);
        t.self_subjects = subject_tokens(&self_subjects);
        for adjective in &polite_adjectives {
            t.polite_adjective_endings.push(adjective.clone());
            let mut past: String = adjective
                .chars()
                .take(adjective.chars().count() - 1)
                .collect();
            past.push_str("かった");
            t.polite_adjective_endings.push(past);
        }
        t
    })
}

/// 書き換える案。元の文節の `start` から `count` 文節を、`forms` の形
/// (新しい順。候補で元の文字に戻せるよう、元の形も含めるかは呼び出し側) にする。
pub struct Rewrite {
    pub start: usize,
    pub count: usize,
    pub forms: Vec<String>,
}

/// 書き換える途中の、元の文節のまとまり。
struct Span {
    start: usize,
    count: usize,
    reading: String,
    original: String,
    forms: Vec<String>,
    english: bool,
}
impl Span {
    fn text(&self) -> &str {
        self.forms.first().map_or(&self.original, String::as_str)
    }
    fn set_text(&mut self, text: String) {
        self.forms.insert(0, text);
    }
}

/// 文節の並び (読み, 文字, 英語か) と直前の文脈 (確定した文字) から、
/// 敬語に書き換える案を返す。
pub fn propose(clauses: &[(String, String, bool)], before: &str) -> Vec<Rewrite> {
    if clauses.is_empty() {
        return Vec::new();
    }
    let spans: Vec<Span> = clauses
        .iter()
        .enumerate()
        .map(|(i, (reading, text, english))| Span {
            start: i,
            count: 1,
            reading: reading.clone(),
            original: text.clone(),
            forms: Vec::new(),
            english: *english,
        })
        .collect();
    convert(spans, before)
        .into_iter()
        .filter(|s| s.count > 1 || s.text() != s.original)
        .map(|s| Rewrite {
            start: s.start,
            count: s.count,
            forms: if s.forms.is_empty() {
                vec![s.original]
            } else {
                s.forms
            },
        })
        .collect()
}

fn convert(clauses: Vec<Span>, before: &str) -> Vec<Span> {
    // 隣接する2〜3文節を連結した読みが定型句に一致する場合、1文節に統合する
    let mut result = merge_multi_clause_idioms(clauses);
    let mut last_content_index = result.len() as i64 - 1;
    while last_content_index >= 0 && is_punctuation_only(result[last_content_index as usize].text())
    {
        last_content_index -= 1;
    }
    if result.len() == 1 && before.is_empty() {
        convert_single(&mut result[0]);
        return result;
    }
    // 直前の確定済みテキストからは「最後の文」だけを引き継ぐ
    let last_before = last_sentence_of(before).to_owned();
    let mut current_sentence = last_before.clone();
    let mut quote_depth = update_quote_depth(0, &last_before);
    for i in 0..result.len() {
        let clause_text = result[i].text().to_owned();
        let clause_reading = result[i].reading.clone();
        current_sentence.push_str(&clause_text);
        let starts_in_quote = quote_depth > 0;
        quote_depth = update_quote_depth(quote_depth, &clause_text);
        if result[i].english {
            continue;
        }
        if is_punctuation_only(&clause_text) && is_punctuation_only(&clause_reading) {
            if has_sentence_break(&clause_text)
                || (has_clause_comma(&clause_text)
                    && (i == 0 || !ends_with_subject_token(result[i - 1].text())))
            {
                current_sentence.clear();
            }
            continue;
        }
        // 引用 (「...」/『...』) の内側にある語句は地の文としてそのまま残す
        if (starts_in_quote && quote_depth > 0) || is_fully_quoted(&clause_text) {
            continue;
        }
        convert_in_sentence(&mut result, i, last_content_index, &mut current_sentence);
    }
    result
}

fn convert_single(span: &mut Span) {
    if is_punctuation_only(span.text()) && is_punctuation_only(&span.reading) {
        return;
    }
    let role = detect_subject_role(span.text());
    if let Some(converted) = convert_clause(
        &span.reading.clone(),
        span.text(),
        true,
        false,
        false,
        role,
        "",
        false,
    ) {
        if converted != span.text() {
            span.set_text(converted);
        }
    }
}

fn convert_in_sentence(
    result: &mut [Span],
    i: usize,
    last_content_index: i64,
    current_sentence: &mut String,
) {
    let clause_text = result[i].text().to_owned();
    let clause_reading = result[i].reading.clone();
    let has_break = has_sentence_break(&clause_text) || has_sentence_break(&clause_reading);
    let next_is_punct = i + 1 < result.len() && is_punctuation_only(result[i + 1].text());
    let next_is_break = next_is_punct && has_sentence_break(result[i + 1].text());
    let has_next_content = (i as i64) < last_content_index;
    let is_sentence_end = !has_next_content || has_break || next_is_break;
    let next_is_question = next_is_punct && is_question(result[i + 1].text());
    let prev_reading = if i > 0 {
        result[i - 1].reading.clone()
    } else {
        String::new()
    };
    let next_reading = result
        .get(i + 1)
        .map(|s| s.reading.clone())
        .unwrap_or_default();
    let next_text = result
        .get(i + 1)
        .map(|s| s.text().to_owned())
        .unwrap_or_default();
    // 次の文節と合わせてすでに敬語になっている場合は二重敬語を防ぐ
    if !next_is_punct && is_already_followed_by_polite(&clause_reading, &next_reading, &next_text) {
        return;
    }
    let subject_role = detect_subject_role_in_sentence(current_sentence, &clause_text);
    let gratitude_follows =
        i + 1 < result.len() && is_gratitude_following(&next_reading, &next_text);
    if let Some(converted) = convert_clause(
        &clause_reading,
        &clause_text,
        is_sentence_end,
        next_is_question,
        gratitude_follows,
        subject_role,
        &prev_reading,
        has_next_content,
    ) {
        if converted != clause_text {
            result[i].set_text(converted);
        }
    }
    if has_break || (has_clause_comma(&clause_text) && !ends_with_subject_token(&clause_text)) {
        current_sentence.clear();
    }
}

fn merge_multi_clause_idioms(clauses: Vec<Span>) -> Vec<Span> {
    let t = tables();
    let mut merged = clauses;
    let mut i = 0;
    while i + 1 < merged.len() {
        let max_span = 3.min(merged.len() - i);
        for span in (2..=max_span).rev() {
            // 句読点・記号だけの文節はまとめない
            if is_punctuation_only(&merged[i + span - 1].reading) {
                continue;
            }
            let reading: String = merged[i..i + span]
                .iter()
                .map(|c| c.reading.as_str())
                .collect();
            let (core, trail) = split_trailing_punctuation(&reading);
            let (core, trail) = (core.to_owned(), trail.to_owned());
            if is_question(&trail) {
                continue;
            }
            let is_at_end = i + span == merged.len()
                || is_punctuation_only(merged[i + span].text())
                || has_sentence_break(&trail);
            let matched = t
                .reading_words
                .get(&core)
                .or_else(|| is_at_end.then(|| t.tail_readings.get(&core)).flatten());
            let Some(matched) = matched else { continue };
            let parts: Vec<Span> = merged.drain(i..i + span).collect();
            let mut span_merged = Span {
                start: parts[0].start,
                count: parts.iter().map(|p| p.count).sum(),
                reading,
                original: parts.iter().map(|p| p.text()).collect(),
                forms: Vec::new(),
                english: false,
            };
            span_merged.set_text(format!("{matched}{trail}"));
            merged.insert(i, span_merged);
            break;
        }
        i += 1;
    }
    merged
}

fn is_gratitude_following(next_reading: &str, next_text: &str) -> bool {
    if next_reading.is_empty() {
        return false;
    }
    tables()
        .gratitude_following
        .iter()
        .any(|g| next_reading.starts_with(g.as_str()))
        || next_text.starts_with("感謝")
        || next_text.starts_with("恐縮")
}

fn has_clause_comma(text: &str) -> bool {
    text.ends_with(['、', '，', ','])
}

fn ends_with_subject_token(text: &str) -> bool {
    let core = text.trim_end_matches(['、', '，', ',']);
    let t = tables();
    t.other_subjects
        .iter()
        .chain(t.self_subjects.iter())
        .any(|token| core.ends_with(token.as_str()))
}

fn last_sentence_of(before: &str) -> &str {
    if before.is_empty() {
        return "";
    }
    let last_break = before.rfind(['\r', '\n', '。', '！', '？', '!', '?']);
    let sentence = match last_break {
        Some(index) => &before[index + before[index..].chars().next().unwrap().len_utf8()..],
        None => before,
    };
    // 読点で節が切れている場合は主語を引き継がない (主語直後は保持)
    if let Some(comma) = sentence.rfind(['、', '，', ',']) {
        if !ends_with_subject_token(&sentence[..comma]) {
            return &sentence[comma + sentence[comma..].chars().next().unwrap().len_utf8()..];
        }
    }
    sentence
}

fn has_sentence_break(text: &str) -> bool {
    text.ends_with(['。', '！', '？', '!', '?'])
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SubjectRole {
    Unknown,
    Other,
    Self_,
    Stated,
}

fn detect_subject_role_in_sentence(sentence: &str, clause: &str) -> SubjectRole {
    let role = detect_subject_role(sentence);
    if role != SubjectRole::Unknown {
        return role;
    }
    let head = sentence.strip_suffix(clause).unwrap_or(sentence);
    let mut chars = head.chars().rev();
    if chars.next() == Some('が') {
        if let Some(prev) = chars.next() {
            if is_nominal_stem(prev) {
                return SubjectRole::Stated;
            }
        }
    }
    role
}

fn detect_subject_role(text: &str) -> SubjectRole {
    if text.chars().count() < 2 {
        return SubjectRole::Unknown;
    }
    let t = tables();
    let last_other = last_token_end(text, &t.other_subjects);
    let last_self = last_token_end(text, &t.self_subjects);
    if last_other < 0 && last_self < 0 {
        return SubjectRole::Unknown;
    }
    if last_other > last_self {
        SubjectRole::Other
    } else {
        SubjectRole::Self_
    }
}

fn last_token_end(text: &str, tokens: &[String]) -> i64 {
    let mut best = -1i64;
    for token in tokens {
        if let Some(index) = text.rfind(token.as_str()) {
            let end = (index + token.len()) as i64;
            if end > best {
                best = end;
            }
        }
    }
    best
}

const POLITE_FOLLOWERS: &[(&[&str], &[&str], &[&str])] = &[
    (&["ありがとう", "ありがと"], &["ござい"], &[]),
    (&["よろしく", "おねがい"], &["おねがい", "いたし"], &[]),
    (&["おつかれ", "おつかれさま"], &["さま", "です"], &[]),
    (&["だいじょうぶ", "もんだいない"], &["です"], &["です"]),
    (&["おせわ"], &["にな"], &["にな"]),
    (&["おまたせ", "しつれい"], &["いたし", "しま"], &[]),
    (&["おわび", "かんしゃ"], &["もうし", "いたし", "しま"], &[]),
    (&["おてすう"], &["をおかけ", "ですが"], &[]),
    (&["おさきに"], &["しつれい"], &["失礼"]),
    (&["りょうかい"], &["いたし", "しま", "です"], &[]),
];

fn is_already_followed_by_polite(reading: &str, next_reading: &str, next_text: &str) -> bool {
    !next_reading.is_empty()
        && POLITE_FOLLOWERS
            .iter()
            .any(|(readings, next_readings, next_texts)| {
                readings.contains(&reading)
                    && (next_readings
                        .iter()
                        .any(|prefix| next_reading.starts_with(prefix))
                        || next_texts
                            .iter()
                            .any(|prefix| next_text.starts_with(prefix)))
            })
}

#[allow(clippy::too_many_arguments)]
fn convert_clause(
    reading: &str,
    text: &str,
    is_sentence_end: bool,
    next_is_question: bool,
    gratitude_follows: bool,
    subject_role: SubjectRole,
    prev_reading: &str,
    has_next_content: bool,
) -> Option<String> {
    let t = tables();
    let (reading_core, reading_punct) = split_trailing_punctuation(reading);
    let (text_core, text_punct) = split_trailing_punctuation(text);
    let punct = if text_punct.is_empty() {
        reading_punct
    } else {
        text_punct
    };
    if reading_core.is_empty() {
        return None;
    }
    let prev_ends_with_te = prev_reading.ends_with('て') || prev_reading.ends_with('で');
    let question = is_question(punct) || next_is_question;
    if is_sentence_end && prev_ends_with_te {
        if let Some(te_aux) = convert_te_auxiliary(reading_core, punct, question) {
            return Some(te_aux);
        }
    }
    if is_sentence_end && question {
        return convert_question(reading_core, text_core, punct, subject_role);
    }
    if text_core.ends_with("くれて") || reading_core.ends_with("くれて") {
        if let Some(tekurete) = convert_tekurete(text_core, gratitude_follows, subject_role) {
            return Some(format!("{tekurete}{punct}"));
        }
    }
    // 相手・目上が主語の文末は尊敬語を優先する
    if is_sentence_end && subject_role == SubjectRole::Other && !is_already_keigo(text_core) {
        let respectful = replace_suffix(
            &apply_in_text_replacements(text_core),
            &t.respectful_suffixes,
            true,
        )
        .or_else(|| t.respectful_readings.get(reading_core).cloned());
        if let Some(respectful) = respectful {
            return Some(format!("{respectful}{punct}"));
        }
    }
    if let Some(word) = t.reading_words.get(reading_core) {
        return Some(format!("{word}{punct}"));
    }
    if is_sentence_end {
        if let Some(tail) = t.tail_readings.get(reading_core) {
            if !is_ambiguous_kanji_tail_reading(reading_core, text_core) {
                return Some(format!("{tail}{punct}"));
            }
        }
    }
    if let Some(prefixed) = convert_with_reading_prefix(reading_core, &|rest| {
        convert_reading_remainder(rest, is_sentence_end)
    }) {
        return Some(format!("{prefixed}{punct}"));
    }
    let rewritten = rewrite_text(
        text_core,
        punct,
        is_sentence_end,
        subject_role,
        prev_reading,
        has_next_content,
    );
    (rewritten != text_core).then(|| format!("{rewritten}{punct}"))
}

fn rewrite_text(
    text_core: &str,
    punct: &str,
    is_sentence_end: bool,
    subject_role: SubjectRole,
    prev_reading: &str,
    has_next_content: bool,
) -> String {
    let mut rewritten = apply_in_text_replacements(text_core);
    let has_trailing_comma = matches!(punct, "、" | "，" | ",");
    if (!is_sentence_end || has_trailing_comma) && rewritten.chars().count() >= 2 {
        rewritten = apply_mid_clause_polite(&rewritten, subject_role, prev_reading);
    }
    if is_sentence_end && !has_trailing_comma {
        polite_sentence_end(&rewritten, subject_role, has_next_content)
    } else {
        rewritten
    }
}

fn replace_suffix(
    text: &str,
    buckets: &SuffixBuckets,
    replaces_one_char_word: bool,
) -> Option<String> {
    let bucket = buckets.get(&text.chars().next_back()?)?;
    for (suffix, replacement) in bucket {
        if text.ends_with(suffix.as_str())
            && (replaces_one_char_word
                || text.chars().count() > suffix.chars().count()
                || suffix.chars().count() >= 2)
        {
            return Some(append_without_duplicate_prefix(
                &text[..text.len() - suffix.len()],
                replacement,
            ));
        }
    }
    None
}

fn polite_sentence_end(
    rewritten: &str,
    subject_role: SubjectRole,
    has_next_content: bool,
) -> String {
    let t = tables();
    if !rewritten.is_empty() && !is_already_keigo(rewritten) {
        if let Some(replaced) = replace_suffix(rewritten, &t.tail_text_suffixes, false)
            .or_else(|| suru_or_godan_sa(rewritten))
        {
            return replaced;
        }
    }
    if is_already_polite(rewritten) {
        return rewritten.into();
    }
    let chars: Vec<char> = rewritten.chars().collect();
    if chars.len() >= 2 && chars[chars.len() - 1] == 'だ' && is_nominal_stem(chars[chars.len() - 2])
    {
        return format!("{}です", &rewritten[..rewritten.len() - 'だ'.len_utf8()]);
    }
    if let Some(polite) = polite_adjective(rewritten) {
        return polite;
    }
    if !has_next_content && subject_role != SubjectRole::Stated && is_request_te_form(rewritten) {
        return format!("{rewritten}ください");
    }
    rewritten.into()
}

fn convert_te_auxiliary(reading_core: &str, punct: &str, question: bool) -> Option<String> {
    let converted = if question {
        match reading_core {
            "ほしい" | "くれ" | "ちょうだい" | "もらえる" | "もらえます" | "もらえますか"
            | "くれます" | "くれますか" => "いただけますでしょうか",
            "くれない" | "くれませんか" | "もらえない" | "もらえませんか" => {
                "いただけませんでしょうか"
            }
            "いい" | "いいです" | "いいですか" | "よい" | "よいです" | "よいですか" => {
                "よろしいでしょうか"
            }
            "いる" | "います" | "るの" | "いるの" => "おりますでしょうか",
            "いた" | "いました" | "たの" | "いたの" => "おりましたでしょうか",
            "みる" | "みます" => "みますでしょうか",
            "みた" | "みました" => "みましたでしょうか",
            "ある" | "あります" | "あるの" => "ありますでしょうか",
            "あった" | "ありました" | "あったの" => "ありましたでしょうか",
            "おく" | "おきます" => "おきますでしょうか",
            "おいた" | "おきました" => "おきましたでしょうか",
            _ => return None,
        }
    } else {
        match reading_core {
            "ほしい" | "くれ" | "ちょうだい" | "もらえる" => "いただけますでしょうか",
            "くれない" | "もらえない" => "いただけませんでしょうか",
            "いい" => "よろしいでしょうか",
            "いる" | "る" | "います" => "おります",
            "いた" | "た" | "いました" => "おりました",
            "いない" | "ない" | "いません" => "おりません",
            "いなかった" | "なかった" | "いませんでした" => "おりませんでした",
            "もらう" | "もらいます" => "いただきます",
            "もらった" | "もらいました" => "いただきました",
            "くれる" | "くれます" => "くださいます",
            "くれた" | "くれました" => "くださいました",
            "みる" | "みます" => "みます",
            "みた" | "みました" => "みました",
            "みて" => "みてください",
            "ある" | "あります" => "あります",
            "あった" | "ありました" => "ありました",
            "おく" | "おきます" => "おきます",
            "おいた" | "おきました" => "おきました",
            "いく" | "いきます" => "まいります",
            "いった" | "いきました" => "まいりました",
            "くる" | "きます" => "まいります",
            "きた" | "きました" => "まいりました",
            "しまう" | "しまいます" => "しまいます",
            "しまった" | "しまいました" => "しまいました",
            _ => return None,
        }
    };
    Some(format!("{converted}{punct}"))
}

fn is_request_te_form(text: &str) -> bool {
    if text.chars().count() < 2 {
        return false;
    }
    if tables()
        .non_request_te
        .iter()
        .any(|ending| text.ends_with(ending.as_str()))
    {
        return false;
    }
    if text.ends_with("して") {
        return true;
    }
    if is_kana_only(text) {
        return false;
    }
    if text.ends_with('で') {
        return text.ends_with("んで") || text.ends_with("いで");
    }
    text.ends_with('て')
}

fn apply_mid_clause_polite(text: &str, subject_role: SubjectRole, prev_reading: &str) -> String {
    let t = tables();
    let prev_ends_with_te = prev_reading.ends_with('て') || prev_reading.ends_with('で');
    if !prev_ends_with_te {
        match text {
            "あれば" | "あったら" => return "ございましたら".into(),
            "なければ" | "なかったら" => return "ございませんでしたら".into(),
            _ => {}
        }
    }
    if subject_role == SubjectRole::Other {
        if let Some(bucket) = text
            .chars()
            .next_back()
            .and_then(|last| t.respectful_mid_clause_suffixes.get(&last))
        {
            for (suffix, replacement) in bucket {
                if text.ends_with(suffix.as_str()) {
                    return append_without_duplicate_prefix(
                        &text[..text.len() - suffix.len()],
                        replacement,
                    );
                }
            }
        }
    }
    if let Some(bucket) = text
        .chars()
        .next_back()
        .and_then(|last| t.mid_clause_suffixes.get(&last))
    {
        for (suffix, replacement) in bucket {
            if !text.ends_with(suffix.as_str()) {
                continue;
            }
            let stem = &text[..text.len() - suffix.len()];
            if matches!(suffix.as_str(), "だけど" | "だけれど" | "だから")
                && (stem.is_empty() || !is_nominal_stem(stem.chars().next_back().unwrap()))
            {
                continue;
            }
            return format!("{stem}{replacement}");
        }
    }
    for (suffix, replacement) in [
        ("したので", "いたしましたので"),
        ("したから", "いたしましたので"),
        ("したけど", "いたしましたが"),
        ("したけれど", "いたしましたが"),
        ("するので", "いたしますので"),
        ("するから", "いたしますので"),
        ("するけど", "いたしますが"),
    ] {
        if text.ends_with(suffix) && is_verbal_noun_stem(&text[..text.len() - suffix.len()]) {
            return format!("{}{replacement}", &text[..text.len() - suffix.len()]);
        }
    }
    text.into()
}

fn convert_tekurete(
    text_core: &str,
    gratitude_follows: bool,
    subject_role: SubjectRole,
) -> Option<String> {
    let aux = if gratitude_follows || subject_role != SubjectRole::Other {
        "いただき"
    } else {
        "くださり"
    };
    for (suffix, respectful_stem) in &tables().tekurete_verbs {
        if text_core.ends_with(suffix.as_str()) {
            let head = &text_core[..text_core.len() - suffix.len()];
            return Some(format!(
                "{}{aux}",
                append_without_duplicate_prefix(head, respectful_stem)
            ));
        }
    }
    if let Some(stem) = text_core.strip_suffix("してくれて") {
        if is_verbal_noun_stem(stem) {
            return Some(format!("{stem}{aux}"));
        }
    }
    if text_core.chars().count() > "くれて".chars().count()
        && (text_core.ends_with("てくれて") || text_core.ends_with("でくれて"))
    {
        return Some(format!(
            "{}{aux}",
            &text_core[..text_core.len() - "くれて".len()]
        ));
    }
    None
}

fn suru_or_godan_sa(text: &str) -> Option<String> {
    for (suffix, suru_replacement, godan_sa_replacement) in &tables().suru_or_godan_suffixes {
        if !text.ends_with(suffix.as_str()) {
            continue;
        }
        let stem = &text[..text.len() - suffix.len()];
        if is_verbal_noun_stem(stem) {
            return Some(format!("{stem}{suru_replacement}"));
        }
        if let Some(godan) = godan_sa_replacement {
            if !stem.is_empty() && !is_kana_only(stem) {
                return Some(format!("{stem}{godan}"));
            }
        }
        return None;
    }
    None
}

fn is_verbal_noun_stem(stem: &str) -> bool {
    let chars: Vec<char> = stem.chars().collect();
    if chars.len() < 2 {
        return false;
    }
    let (a, b) = (chars[chars.len() - 2], chars[chars.len() - 1]);
    (is_kanji(a) && is_kanji(b)) || (is_katakana(a) && is_katakana(b))
}

fn is_kanji(c: char) -> bool {
    ('\u{3400}'..='\u{4dbf}').contains(&c)
        || ('\u{4e00}'..='\u{9fff}').contains(&c)
        || ('\u{f900}'..='\u{faff}').contains(&c)
        || matches!(c, '々' | '〆' | '〇')
}

fn is_katakana(c: char) -> bool {
    ('ァ'..='ヺ').contains(&c) || c == 'ー'
}

fn convert_question(
    reading_core: &str,
    text_core: &str,
    punct: &str,
    subject_role: SubjectRole,
) -> Option<String> {
    let t = tables();
    if subject_role == SubjectRole::Self_ {
        let humble = t.tail_readings.get(reading_core).cloned().or_else(|| {
            replace_suffix(
                &apply_in_text_replacements(text_core),
                &t.tail_text_suffixes,
                true,
            )
        });
        if let Some(humble) = humble {
            return Some(format!("{humble}でしょうか{punct}"));
        }
    }
    if let Some(word) = t.question_readings.get(reading_core) {
        return Some(format!("{word}{punct}"));
    }
    if let Some(prefixed) =
        convert_with_reading_prefix(reading_core, &|tail| t.question_readings.get(tail).cloned())
    {
        return Some(format!("{prefixed}{punct}"));
    }
    let text = apply_in_text_replacements(text_core);
    let rewritten = replace_suffix(&text, &t.question_suffixes, true)
        .unwrap_or_else(|| polite_question(&text, subject_role));
    (rewritten != text_core).then(|| format!("{rewritten}{punct}"))
}

fn polite_question(text: &str, subject_role: SubjectRole) -> String {
    if ["でしょうか", "ますか", "ましたか", "ですか", "ませんか"]
        .iter()
        .any(|ending| text.ends_with(ending))
    {
        return text.into();
    }
    let suru = if subject_role == SubjectRole::Stated {
        "し"
    } else {
        "され"
    };
    if text.ends_with("した") && is_verbal_noun_stem(&text[..text.len() - "した".len()]) {
        return format!(
            "{}{suru}ましたでしょうか",
            &text[..text.len() - "した".len()]
        );
    }
    if text.ends_with("する") && is_verbal_noun_stem(&text[..text.len() - "する".len()]) {
        return format!("{}{suru}ますでしょうか", &text[..text.len() - "する".len()]);
    }
    let chars: Vec<char> = text.chars().collect();
    if chars.len() >= 2 && chars[chars.len() - 1] == 'だ' && is_nominal_stem(chars[chars.len() - 2])
    {
        return format!("{}でしょうか", &text[..text.len() - 'だ'.len_utf8()]);
    }
    if polite_adjective(text).is_some() {
        return format!("{text}でしょうか");
    }
    text.into()
}

fn append_without_duplicate_prefix(stem: &str, replacement: &str) -> String {
    if (stem.ends_with('ご') && replacement.starts_with('ご'))
        || (stem.ends_with('お') && replacement.starts_with('お'))
    {
        let head = &stem[..stem.len() - stem.chars().next_back().unwrap().len_utf8()];
        return format!("{head}{replacement}");
    }
    format!("{stem}{replacement}")
}

fn apply_in_text_replacements(text: &str) -> String {
    let t = tables();
    if text.chars().count() < 2
        || !t
            .in_text_replacements
            .iter()
            .any(|(from, _, _)| text.contains(from.as_str()))
    {
        return text.into();
    }
    let mut rewritten = text.to_owned();
    for (from, to, require_end_boundary) in &t.in_text_replacements {
        let mut search_from = 0;
        while search_from + from.len() <= rewritten.len() {
            let Some(found) = rewritten[search_from..].find(from.as_str()) else {
                break;
            };
            let index = search_from + found;
            if !is_inside_quotes(&rewritten, index)
                && is_replacement_boundary(&rewritten, index)
                && (!require_end_boundary
                    || is_replacement_end_boundary(&rewritten, index + from.len()))
            {
                if matches!(from.as_str(), "問題ない" | "大丈夫") {
                    if let Some(next) = rewritten[index + from.len()..].chars().next() {
                        if "かでだとみそ".contains(next) {
                            search_from =
                                index + rewritten[index..].chars().next().unwrap().len_utf8();
                            continue;
                        }
                    }
                }
                rewritten = format!(
                    "{}{}{}",
                    &rewritten[..index],
                    to,
                    &rewritten[index + from.len()..]
                );
                search_from = index + to.len();
            } else {
                search_from = index + rewritten[index..].chars().next().unwrap().len_utf8();
            }
        }
    }
    rewritten
}

fn is_ambiguous_kanji_tail_reading(reading_core: &str, text_core: &str) -> bool {
    (matches!(
        reading_core,
        "あげる" | "あげます" | "あげた" | "あげました"
    ) && !is_kana_only(text_core))
        || (reading_core == "いった" && text_core.contains('言'))
        || (matches!(reading_core, "きた" | "きます" | "きました")
            && !is_kana_only(text_core)
            && !text_core.contains('来'))
}

fn update_quote_depth(mut depth: i64, text: &str) -> i64 {
    for c in text.chars() {
        match c {
            '「' | '『' => depth += 1,
            '」' | '』' if depth > 0 => depth -= 1,
            _ => {}
        }
    }
    depth
}

fn is_fully_quoted(text: &str) -> bool {
    let (core, _) = split_trailing_punctuation(text);
    let chars: Vec<char> = core.chars().collect();
    chars.len() >= 2
        && ((chars[0] == '「' && chars[chars.len() - 1] == '」')
            || (chars[0] == '『' && chars[chars.len() - 1] == '』'))
}

fn is_inside_quotes(text: &str, index: usize) -> bool {
    update_quote_depth(0, &text[..index]) > 0
}

fn is_replacement_boundary(text: &str, index: usize) -> bool {
    if index == 0 {
        return true;
    }
    let prev = text[..index].chars().next_back().unwrap();
    matches!(
        prev,
        '、' | '。'
            | '，'
            | '．'
            | ','
            | '.'
            | '！'
            | '？'
            | '!'
            | '?'
            | ' '
            | '　'
            | '（'
            | '('
            | 'は'
            | 'が'
            | 'を'
            | 'に'
            | 'で'
            | 'と'
            | 'も'
            | 'の'
            | 'へ'
            | 'か'
            | 'て'
    )
}

fn is_replacement_end_boundary(text: &str, end_index: usize) -> bool {
    if end_index >= text.len() {
        return true;
    }
    let next = text[end_index..].chars().next().unwrap();
    matches!(
        next,
        '、' | '。'
            | '，'
            | '．'
            | ','
            | '.'
            | '！'
            | '？'
            | '!'
            | '?'
            | ' '
            | '　'
            | '」'
            | '）'
            | ')'
            | 'は'
            | 'が'
            | 'を'
            | 'に'
            | 'で'
            | 'と'
            | 'も'
            | 'の'
            | 'へ'
            | 'か'
            | 'だ'
    )
}

fn polite_adjective(text: &str) -> Option<String> {
    let last = text.chars().next_back()?;
    if text.chars().count() < 2 || !matches!(last, 'い' | 'た') {
        return None;
    }
    tables()
        .polite_adjective_endings
        .iter()
        .any(|ending| text.ends_with(ending.as_str()))
        .then(|| format!("{text}です"))
}

fn is_already_keigo(text: &str) -> bool {
    text.chars().next_back().is_some_and(|last| {
        matches!(last, 'す' | 'た' | 'ん' | 'か' | 'い')
            && tables()
                .already_keigo
                .iter()
                .any(|ending| text.ends_with(ending.as_str()))
    })
}

fn is_already_polite(text: &str) -> bool {
    text.chars().next_back().is_some_and(|last| {
        matches!(last, 'す' | 'た' | 'ん' | 'か' | 'い' | 'せ' | 'う')
            && tables()
                .already_polite
                .iter()
                .any(|ending| text.ends_with(ending.as_str()))
    })
}

fn is_nominal_stem(c: char) -> bool {
    is_kanji(c)
        || is_katakana(c)
        || matches!(c, '%' | '％' | '）' | ')' | '」')
        || c.is_ascii_alphanumeric()
}

fn is_punctuation_char(c: char) -> bool {
    matches!(
        c,
        '。' | '、' | '．' | '，' | '.' | ',' | '！' | '？' | '!' | '?' | '…' | '‥'
    )
}

fn is_punctuation_only(text: &str) -> bool {
    !text.is_empty() && text.chars().all(is_punctuation_char)
}

fn is_question(punct: &str) -> bool {
    punct.contains('？') || punct.contains('?')
}

fn convert_reading_remainder(reading: &str, is_sentence_end: bool) -> Option<String> {
    let t = tables();
    if let Some(word) = t.reading_words.get(reading) {
        return Some(word.clone());
    }
    if is_sentence_end {
        if let Some(tail) = t.tail_readings.get(reading) {
            return Some(tail.clone());
        }
    }
    convert_with_reading_prefix(reading, &|rest| {
        convert_reading_remainder(rest, is_sentence_end)
    })
}

fn convert_with_reading_prefix(
    reading: &str,
    convert_rest: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    let t = tables();
    let bucket = t.reading_prefixes.get(&reading.chars().next()?)?;
    for (reading_prefix, keigo_prefix, allows_particle) in bucket {
        let Some(rest) = reading.strip_prefix(reading_prefix.as_str()) else {
            continue;
        };
        if rest.is_empty() {
            return Some(keigo_prefix.clone());
        }
        if *allows_particle {
            for particle in &t.particles {
                let Some(tail) = rest.strip_prefix(particle.as_str()) else {
                    continue;
                };
                if tail.is_empty() {
                    return Some(format!("{keigo_prefix}{particle}"));
                }
                if let Some(converted) = convert_rest(tail) {
                    return Some(format!("{keigo_prefix}{particle}{converted}"));
                }
            }
        }
        if let Some(converted) = convert_rest(rest) {
            return Some(format!("{keigo_prefix}{converted}"));
        }
    }
    None
}

fn is_kana_only(text: &str) -> bool {
    text.chars()
        .all(|c| ('ぁ'..='ゖ').contains(&c) || ('ァ'..='ヺ').contains(&c) || c == 'ー')
}

fn split_trailing_punctuation(text: &str) -> (&str, &str) {
    let mut end = text.len();
    while end > 0 {
        let prev = text[..end].chars().next_back().unwrap();
        if !is_punctuation_char(prev) {
            break;
        }
        end -= prev.len_utf8();
        if end == 0 {
            break;
        }
    }
    if end == text.len() {
        (text, "")
    } else {
        (&text[..end], &text[end..])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rewrite(clauses: &[(&str, &str)]) -> Vec<String> {
        let input: Vec<(String, String, bool)> = clauses
            .iter()
            .map(|(reading, text)| (reading.to_string(), text.to_string(), false))
            .collect();
        let rewrites = propose(&input, "");
        let mut output: Vec<String> = clauses.iter().map(|(_, text)| text.to_string()).collect();
        for rewrite in rewrites.iter().rev() {
            output.splice(
                rewrite.start..rewrite.start + rewrite.count,
                [rewrite.forms[0].clone()],
            );
        }
        output
    }

    #[test]
    fn keigo_rewrites_clauses_like_upstream() {
        // #2385: りょうかい → 承知いたしました
        assert_eq!(rewrite(&[("りょうかい", "了解")]), ["承知いたしました"]);
        assert_eq!(
            rewrite(&[("りょうかい", "りょうかい")]),
            ["承知いたしました"]
        );
        // 隣り合う文節の定型句は1文節にまとめる
        assert_eq!(
            rewrite(&[("うちの", "うちの"), ("かいしゃ", "会社")]),
            ["弊社"]
        );
        // 引用の中は変えない
        assert_eq!(
            rewrite(&[("「", "「"), ("りょうかい", "了解"), ("」", "」")]),
            ["「", "了解", "」"]
        );
        // すでに敬語なら二重にしない
        assert_eq!(
            rewrite(&[("りょうかい", "了解"), ("いたしました", "いたしました")]),
            ["了解", "いたしました"]
        );
    }
}
