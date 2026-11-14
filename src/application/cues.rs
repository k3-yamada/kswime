//! Which of several words with the same reading fits the words around it.
//!
//! A small table written for kswime (`cues.tsv`): a reading, a surface, and
//! kana that tend to stand near that surface (はし・橋 — わたる; はし・箸 —
//! たべ).  When one of the cues is in the run being converted, outside the
//! word itself, the word is cheaper by `CUE_BONUS`.  Reading and surface are
//! matched as prefixes, so one line covers a verb's forms.
//!
//! The table only moves the order among homophones; a word the user chose
//! (the history) is counted on top of it and still wins.

use std::collections::HashMap;
use std::sync::OnceLock;

/// How much cheaper a word is when one of its cues is near: about the cost
/// gap between two common homophones.
pub const CUE_BONUS: i64 = 3000;

struct Cue {
    surface: Vec<char>,
    near: Vec<Vec<char>>,
}

struct Table {
    by_reading: HashMap<Vec<char>, Vec<Cue>>,
    max_reading: usize,
}

fn table() -> &'static Table {
    static TABLE: OnceLock<Table> = OnceLock::new();
    TABLE.get_or_init(|| parse(include_str!("cues.tsv")))
}

fn parse(text: &str) -> Table {
    let mut by_reading: HashMap<Vec<char>, Vec<Cue>> = HashMap::new();
    let mut max_reading = 0;
    for line in text.lines() {
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let mut columns = line.split('\t');
        let (Some(reading), Some(surface), Some(near)) = (columns.next(), columns.next(), columns.next()) else { continue };
        let reading: Vec<char> = reading.trim().chars().collect();
        let near: Vec<Vec<char>> = near.split(',').map(|c| c.trim().chars().collect::<Vec<char>>()).filter(|c| !c.is_empty()).collect();
        if reading.is_empty() || surface.trim().is_empty() || near.is_empty() {
            continue;
        }
        max_reading = max_reading.max(reading.len());
        by_reading.entry(reading).or_default().push(Cue { surface: surface.trim().chars().collect(), near });
    }
    Table { by_reading, max_reading }
}

fn contains(hay: &[char], needle: &[char]) -> bool {
    needle.len() <= hay.len() && hay.windows(needle.len()).any(|w| w == needle)
}

/// The bonus of the word `surface`, read `kana[pos..pos + len]`, from the
/// rest of `kana` (0 when the table has nothing on it or no cue is there).
pub fn bonus(kana: &[char], pos: usize, len: usize, surface: &str) -> i64 {
    let t = table();
    let reading = &kana[pos..pos + len];
    for stem in 1..=len.min(t.max_reading) {
        let Some(cues) = t.by_reading.get(&reading[..stem]) else { continue };
        for cue in cues {
            if !surface.chars().zip(&cue.surface).all(|(a, b)| a == *b) || surface.chars().count() < cue.surface.len() {
                continue;
            }
            let (before, after) = (&kana[..pos], &kana[pos + len..]);
            if cue.near.iter().any(|n| contains(before, n) || contains(after, n)) {
                return CUE_BONUS;
            }
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chars(s: &str) -> Vec<char> {
        s.chars().collect()
    }

    #[test]
    fn a_cue_outside_the_word_makes_it_cheaper() {
        let kana = chars("はしをわたる");
        assert_eq!(bonus(&kana, 0, 2, "橋"), CUE_BONUS);
        assert_eq!(bonus(&kana, 0, 2, "箸"), 0);
        // the cue must not be the word itself, and a word the table lacks gets nothing
        assert_eq!(bonus(&chars("かんしん"), 0, 4, "関心"), 0);
        assert_eq!(bonus(&kana, 3, 3, "渡る"), 0);
    }

    #[test]
    fn one_line_covers_the_forms_of_a_verb() {
        for (kana, len, surface) in [("いえにかえる", 3, "帰る"), ("いえにかえった", 3, "帰っ"), ("いえにかえります", 3, "帰り")] {
            let kana = chars(kana);
            assert_eq!(bonus(&kana, 3, len, surface), CUE_BONUS, "{surface}");
        }
        assert_eq!(bonus(&chars("よていをかえる"), 4, 3, "変える"), CUE_BONUS);
        assert_eq!(bonus(&chars("よていをかえる"), 4, 3, "帰る"), 0);
    }

    #[test]
    fn every_line_of_the_table_is_read() {
        let lines = include_str!("cues.tsv").lines().filter(|l| !l.trim().is_empty() && !l.starts_with('#')).count();
        let read: usize = table().by_reading.values().map(|v| v.len()).sum();
        assert_eq!(read, lines);
    }
}
