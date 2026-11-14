//! The user's own words: a tab-separated file (`reading<TAB>surface`) layered
//! over any `Knowledge`.
//!
//! `WithUserWords` answers every question the way the base knowledge does,
//! except that Japanese lookups also see the user's words.  A user word is
//! cheap, so it wins over the dictionary's words for the same reading, and the
//! dictionary's words stay behind it as candidates.

use crate::domain::romaji::RomajiTable;
use crate::domain::transliterate::joins_prefix_with_small_kana;
use crate::domain::{
    Completion, EnWord, EnglishLexicon, JaEntry, JapaneseLexicon, Knowledge, LoanwordBridge, PosGrammar, PosIds,
};
use std::collections::HashMap;

/// Word cost of a user word: cheaper than nearly every dictionary word, so it
/// comes first among the same reading and beats a split of the same kana.
const USER_WORD_COST: u16 = 1000;

/// The part of speech a user word has, which decides what may follow it
/// (a proper noun takes さん, a verbal noun takes する).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UserPos {
    /// 名詞 (the default)
    #[default]
    Noun,
    /// 固有名詞
    Proper,
    /// サ変名詞
    SahenNoun,
}

impl UserPos {
    fn from_name(name: &str) -> Option<UserPos> {
        match name {
            "" | "名詞" => Some(UserPos::Noun),
            "固有名詞" => Some(UserPos::Proper),
            "サ変名詞" | "サ変" => Some(UserPos::SahenNoun),
            _ => None,
        }
    }
}

/// One line of the user dictionary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserWord {
    /// hiragana
    pub reading: String,
    pub surface: String,
    pub pos: UserPos,
}

/// Parse the file text: `reading<TAB>surface[<TAB>part of speech]` per line.
/// Blank lines and `#` comments are skipped; a katakana reading is turned
/// into hiragana; a line without a tab, with an empty side, with a reading
/// that is not kana or with a part of speech it does not know is ignored (a
/// typo in one line must not lose the others).
pub fn parse(text: &str) -> Vec<UserWord> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim_end_matches('\r');
            if line.trim().is_empty() || line.trim_start().starts_with('#') {
                return None;
            }
            let mut columns = line.split('\t');
            let reading: String = columns.next()?.trim().chars().map(to_hiragana).collect();
            let surface = columns.next()?.trim();
            let pos = UserPos::from_name(columns.next().unwrap_or("").trim())?;
            if reading.is_empty() || surface.is_empty() || !reading.chars().all(is_reading_char) {
                return None;
            }
            Some(UserWord { reading, surface: surface.to_string(), pos })
        })
        .collect()
}

/// The file text with `reading<TAB>surface` added as its last line (how the
/// front-end registers a word on the spot).  The text is returned unchanged
/// when the same pair is already there; `None` when the pair could not be a
/// line of the file (an empty side, a reading that is not kana, a tab or a
/// line break in the surface), so nothing unreadable is ever written.
pub fn add(text: &str, reading: &str, surface: &str) -> Option<String> {
    let surface = surface.trim();
    if surface.chars().any(|c| matches!(c, '\t' | '\n' | '\r')) || surface.starts_with('#') {
        return None;
    }
    let line = format!("{}\t{}", reading.trim(), surface);
    let word = parse(&line).pop()?;
    if parse(text).iter().any(|w| w.reading == word.reading && w.surface == word.surface) {
        return Some(text.to_string());
    }
    let mut out = text.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(&word.reading);
    out.push('\t');
    out.push_str(&word.surface);
    out.push('\n');
    Some(out)
}

fn to_hiragana(c: char) -> char {
    match c {
        'ァ'..='ヶ' => char::from_u32(c as u32 - 0x60).unwrap_or(c),
        _ => c,
    }
}

fn is_reading_char(c: char) -> bool {
    matches!(c, 'ぁ'..='ゖ' | 'ー')
}

fn is_katakana_only(surface: &str) -> bool {
    surface.chars().all(|c| matches!(c, 'ァ'..='ヶ' | 'ー'))
}

/// A `Knowledge` that adds the user's words to `kb`.
pub struct WithUserWords<'a> {
    kb: &'a (dyn Knowledge + Sync),
    /// reading → the user's entries followed by the dictionary's, cheapest first
    merged: HashMap<Vec<char>, Vec<JaEntry<'a>>>,
    user_max_len: usize,
}

impl<'a> WithUserWords<'a> {
    /// Surfaces are leaked: entries borrow their text for as long as the
    /// model does, and a dictionary is built once per change of the file.
    pub fn new(kb: &'a (dyn Knowledge + Sync), words: &[UserWord]) -> Self {
        let ids = kb.pos();
        let mut merged: HashMap<Vec<char>, Vec<JaEntry<'a>>> = HashMap::new();
        let mut user_max_len = 0;
        for word in words {
            let key: Vec<char> = word.reading.chars().collect();
            user_max_len = user_max_len.max(key.len());
            let list = merged.entry(key.clone()).or_insert_with(|| kb.lookup(&key).to_vec());
            let leaked: &'static str = Box::leak(word.surface.clone().into_boxed_str());
            let pos = match word.pos {
                UserPos::Noun => ids.noun_general,
                UserPos::Proper => ids.noun_proper,
                UserPos::SahenNoun => ids.noun_sahen,
            };
            list.push(JaEntry { surface: leaked, lid: pos, rid: pos, cost: USER_WORD_COST, kata_only: is_katakana_only(&word.surface) });
        }
        for list in merged.values_mut() {
            list.sort_by_key(|e| e.cost);
            // the same word twice (one the dictionary already has, or listed
            // twice) keeps its cheapest entry
            let mut seen: Vec<(&str, u16, u16)> = Vec::new();
            list.retain(|e| {
                let key = (e.surface, e.lid, e.rid);
                let fresh = !seen.contains(&key);
                seen.push(key);
                fresh
            });
        }
        WithUserWords { kb, merged, user_max_len }
    }

    pub fn is_empty(&self) -> bool {
        self.merged.is_empty()
    }
}

impl JapaneseLexicon for WithUserWords<'_> {
    fn lookup(&self, reading: &[char]) -> &[JaEntry<'_>] {
        match self.merged.get(reading) {
            Some(list) => list,
            None => self.kb.lookup(reading),
        }
    }

    fn has_prefix(&self, prefix: &[char]) -> bool {
        self.merged.keys().any(|k| k.starts_with(prefix)) || self.kb.has_prefix(prefix)
    }

    fn prefixes(&self, kana: &[char], max_len: usize) -> Vec<(usize, &JaEntry<'_>)> {
        // the base entries of a reading the user also has are already inside
        // the merged list
        let mut out: Vec<(usize, &JaEntry<'_>)> =
            self.kb.prefixes(kana, max_len).into_iter().filter(|(len, _)| !self.merged.contains_key(&kana[..*len])).collect();
        for len in 1..=self.user_max_len.min(kana.len()).min(max_len) {
            if let Some(list) = self.merged.get(&kana[..len]) {
                out.extend(list.iter().map(|e| (len, e)));
            }
        }
        out
    }

    fn max_reading_len(&self) -> usize {
        self.kb.max_reading_len().max(self.user_max_len)
    }

    fn completions(&self, prefix: &[char], limit: usize) -> Vec<Completion<'_>> {
        // the user's own words come first, then the dictionary's
        let mut mine: Vec<Completion<'_>> = self
            .merged
            .iter()
            .filter(|(reading, _)| reading.len() > prefix.len() && reading.starts_with(prefix))
            .map(|(reading, list)| (reading.iter().collect::<String>(), list))
            .filter(|(reading, _)| !joins_prefix_with_small_kana(reading, prefix.len()))
            .flat_map(|(reading, list)| list.iter().filter(|e| e.cost == USER_WORD_COST).map(move |entry| Completion { reading: reading.clone(), entry }))
            .collect();
        mine.sort_by(|a, b| a.entry.surface.cmp(b.entry.surface));
        mine.extend(self.kb.completions(prefix, limit));
        let mut seen: Vec<&str> = Vec::new();
        mine.retain(|c| {
            let fresh = !seen.contains(&c.entry.surface);
            seen.push(c.entry.surface);
            fresh
        });
        mine.truncate(limit);
        mine
    }
}

impl PosGrammar for WithUserWords<'_> {
    fn pos(&self) -> PosIds {
        self.kb.pos()
    }
    fn connection(&self, left_rid: u16, right_lid: u16) -> i32 {
        self.kb.connection(left_rid, right_lid)
    }
    fn is_function(&self, lid: u16) -> bool {
        self.kb.is_function(lid)
    }
    fn is_boundary(&self, left_rid: u16, right_lid: u16) -> bool {
        self.kb.is_boundary(left_rid, right_lid)
    }
    fn prefix_penalty(&self, lid: u16) -> i32 {
        self.kb.prefix_penalty(lid)
    }
    fn suffix_penalty(&self, rid: u16) -> i32 {
        self.kb.suffix_penalty(rid)
    }
}

impl EnglishLexicon for WithUserWords<'_> {
    fn word(&self, w: &str) -> Option<EnWord> {
        self.kb.word(w)
    }
    fn spelling_cost(&self, w: &str) -> i32 {
        self.kb.spelling_cost(w)
    }
}

impl LoanwordBridge for WithUserWords<'_> {
    fn english_for_kana(&self, kana_loose: &str) -> &[&str] {
        self.kb.english_for_kana(kana_loose)
    }
    fn katakana_for_english(&self, word: &str) -> &[&str] {
        self.kb.katakana_for_english(word)
    }
}

impl Knowledge for WithUserWords<'_> {
    fn romaji(&self) -> &RomajiTable {
        self.kb.romaji()
    }
}
