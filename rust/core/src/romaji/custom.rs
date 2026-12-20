// SPDX-License-Identifier: GPL-3.0-or-later
// ParseCustomTable/MatchCustom from the upstream RomajiDetector.
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    marker::PhantomData,
    rc::Rc,
    sync::Arc,
};

#[derive(Debug, Default, PartialEq, Eq)]
pub struct CustomTable {
    entries: BTreeMap<String, String>,
    partials: BTreeSet<String>,
    max_length: usize,
}
impl CustomTable {
    pub fn entries(&self) -> &BTreeMap<String, String> {
        &self.entries
    }
    pub fn parse(text: &str) -> Self {
        let mut entries = BTreeMap::new();
        for line in text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
        {
            let mut fields = line.split(['\t', ' ', '　']).filter(|s| !s.is_empty());
            let (Some(spelling), Some(kana)) = (fields.next(), fields.next()) else {
                continue;
            };
            let spelling = spelling.to_ascii_lowercase();
            if !spelling.bytes().all(|c| c.is_ascii_lowercase())
                || kana.bytes().any(|c| c.is_ascii_lowercase())
            {
                continue;
            }
            entries.insert(spelling, kana.to_owned());
        }
        let mut partials = BTreeSet::new();
        let mut max_length = 0;
        for spelling in entries.keys() {
            max_length = max_length.max(spelling.len());
            for length in 1..spelling.len() {
                partials.insert(spelling[..length].to_owned());
            }
        }
        Self {
            entries,
            partials,
            max_length,
        }
    }
    /// 組み込みの AZIK 表 (設定「ローマ字の表」#2027)。本家
    /// dictionaries/tables/romaji-azik.txt (benizara の AZIK.bnz 由来、MIT) を
    /// そのまま組み込む。辞書担当の取り込みとは別に、表として内蔵する。
    pub fn preset_azik() -> Arc<Self> {
        static AZIK: std::sync::OnceLock<Arc<CustomTable>> = std::sync::OnceLock::new();
        AZIK.get_or_init(|| Arc::new(Self::parse(include_str!("romaji-azik.txt"))))
            .clone()
    }
    /// `other` の綴りを優先して重ねた表 (自分の romaji.txt が組み込み表に勝つ)。
    pub fn merged(&self, other: &Self) -> Self {
        let mut entries = self.entries.clone();
        entries.extend(other.entries.iter().map(|(k, v)| (k.clone(), v.clone())));
        let mut partials = BTreeSet::new();
        let mut max_length = 0;
        for spelling in entries.keys() {
            max_length = max_length.max(spelling.len());
            for length in 1..spelling.len() {
                partials.insert(spelling[..length].to_owned());
            }
        }
        Self {
            entries,
            partials,
            max_length,
        }
    }
    /// 設定「ローマ字の表」と自分の表から、実際に使う表を作る。
    pub fn effective(azik: bool, user: Option<Arc<Self>>) -> Option<Arc<Self>> {
        match (azik, user) {
            (false, user) => user,
            (true, None) => Some(Self::preset_azik()),
            (true, Some(user)) => Some(Arc::new(Self::preset_azik().merged(&user))),
        }
    }
    pub fn load(directory: &std::path::Path) -> std::io::Result<Option<Arc<Self>>> {
        let bytes = match std::fs::read(directory.join("romaji.txt")) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let (text, _) = crate::user_dictionary::decode(&bytes)?;
        let table = Self::parse(&text);
        Ok((!table.entries.is_empty()).then(|| Arc::new(table)))
    }
    pub(crate) fn matches<'a>(&'a self, rest: &str) -> Option<(usize, &'a str)> {
        for length in (1..=self.max_length.min(rest.len())).rev() {
            let Some(piece) = rest.get(..length) else {
                continue;
            };
            if length == rest.len()
                && length < self.max_length
                && self.partials.contains(piece)
                && !self.entries.contains_key(piece)
            {
                return None;
            }
            if let Some(kana) = self.entries.get(piece) {
                return Some((length, kana));
            }
        }
        None
    }
    pub(crate) fn partial(&self, rest: &str) -> bool {
        self.partials.contains(rest)
    }
}

thread_local! { static ACTIVE:RefCell<Option<Arc<CustomTable>>> = const { RefCell::new(None) }; }
pub(crate) fn current() -> Option<Arc<CustomTable>> {
    ACTIVE.with(|table| table.borrow().clone())
}
/// Each synchronous session operation scopes its own table. Nested/reentrant
/// calls and unwinding restore the previous session; no process-wide override.
pub(crate) struct Scope {
    previous: Option<Arc<CustomTable>>,
    _thread: PhantomData<Rc<()>>,
}
impl Scope {
    pub fn new(table: Option<Arc<CustomTable>>) -> Self {
        Self {
            previous: ACTIVE.with(|s| s.replace(table)),
            _thread: PhantomData,
        }
    }
}
impl Drop for Scope {
    fn drop(&mut self) {
        ACTIVE.with(|s| s.replace(self.previous.take()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preset_azik_and_user_table_wins() {
        // #2027: kz = かん、q = ん、kt = こと。っ は子音2回 (katta)。
        let azik = CustomTable::effective(true, None).unwrap();
        assert_eq!(azik.entries().len(), 227);
        let _scope = Scope::new(Some(azik));
        assert_eq!(crate::romaji::hiragana("kzji", true), "かんじ");
        assert_eq!(crate::romaji::hiragana("ktba", true), "ことば");
        assert_eq!(crate::romaji::hiragana("katta", true), "かった");
        assert_eq!(crate::romaji::hiragana("q", true), "ん");
        drop(_scope);
        // 自分の romaji.txt の綴りは組み込み表より優先する。
        let user = Arc::new(CustomTable::parse("kz\tくず\n"));
        let merged = CustomTable::effective(true, Some(user)).unwrap();
        let _scope = Scope::new(Some(merged));
        assert_eq!(crate::romaji::hiragana("kz", true), "くず");
        assert_eq!(crate::romaji::hiragana("kt", true), "こと");
    }
    #[test]
    fn nested_scopes_restore_builtins_and_unwind_to_the_previous_table() {
        let original = crate::romaji::hiragana("kk", true);
        let a = Arc::new(CustomTable::parse("kk\tきん\n"));
        let b = Arc::new(CustomTable::parse("kk\tかい\n"));
        {
            let _outer = Scope::new(Some(a));
            assert_eq!(crate::romaji::hiragana("kk", true), "きん");
            {
                let _plain = Scope::new(None);
                assert_eq!(crate::romaji::hiragana("kk", true), original);
            }
            let result = std::panic::catch_unwind(|| {
                let _nested = Scope::new(Some(b));
                assert_eq!(crate::romaji::hiragana("kk", true), "かい");
                panic!("test unwind");
            });
            assert!(result.is_err());
            assert_eq!(crate::romaji::hiragana("kk", true), "きん");
        }
        assert_eq!(crate::romaji::hiragana("kk", true), original);
    }
}
