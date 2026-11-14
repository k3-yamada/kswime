//! What the user chose when words were converted: a bias that lifts a chosen
//! word above the default, and how often each word (and each word after the
//! one before it) was used.
//!
//! Plain data and a plain-text file: the front-end reads and writes the file,
//! the engine only turns it into this type and back (like `Weights`).  Nothing
//! here knows what a dictionary is.

use std::collections::HashMap;

/// Smallest bias a chosen word gets, however close its cost was.
const BIAS_FLOOR: i32 = 2500;
/// Largest bias: the same ceiling as a learned language correction.
const BIAS_CEILING: i32 = 7500;
/// Added to the cost gap, so a choice wins by a margin and not by a tie.
const BIAS_MARGIN: i32 = 500;
/// What a word loses when another word is chosen over it.
const PASS_OVER_LOSS: i32 = 2500;

/// What one use of a word is worth in prediction, and the most uses counted.
const USE_POINT: i64 = 1500;
const USE_POINTS_CAP: u32 = 5;
/// What one use right after the word before is worth, and the most counted.
const PAIR_POINT: i64 = 1000;
const PAIR_POINTS_CAP: u32 = 4;

const FILE_HEADER: &str = "# kswime history v1";

/// One history for every engine of a process: what is learned in one input
/// field applies in the next, and no engine overwrites another's file.
pub type SharedHistory = std::sync::Arc<std::sync::Mutex<History>>;

/// A history of its own, empty.
pub fn new_shared() -> SharedHistory {
    std::sync::Arc::new(std::sync::Mutex::new(History::new()))
}

/// How many words and word pairs are kept; the least recently used go first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HistoryCaps {
    pub words: usize,
    pub bigrams: usize,
}

impl Default for HistoryCaps {
    fn default() -> Self {
        HistoryCaps { words: 5_000, bigrams: 5_000 }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WordStat {
    reading: Vec<char>,
    bias: i32,
    count: u32,
    last: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct NextStat {
    reading: Vec<char>,
    surface: String,
    count: u32,
    last: u64,
}

#[derive(Debug, Clone)]
pub struct History {
    /// by surface; a surface can have several readings
    words: HashMap<String, Vec<WordStat>>,
    /// by the surface of the word before
    bigrams: HashMap<String, Vec<NextStat>>,
    /// advances with every change; it orders "recently", not the clock
    tick: u64,
    caps: HistoryCaps,
}

impl Default for History {
    fn default() -> Self {
        History::new()
    }
}

impl History {
    pub fn new() -> History {
        History::with_caps(HistoryCaps::default())
    }

    pub fn with_caps(caps: HistoryCaps) -> History {
        History { words: HashMap::new(), bigrams: HashMap::new(), tick: 0, caps }
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty() && self.bigrams.is_empty()
    }

    pub fn clear(&mut self) {
        self.words.clear();
        self.bigrams.clear();
        self.tick = 0;
    }

    /// Words kept (a surface under two readings is two).
    pub fn word_count(&self) -> usize {
        self.words.values().map(Vec::len).sum()
    }

    fn bigram_count(&self) -> usize {
        self.bigrams.values().map(Vec::len).sum()
    }

    // ---- reading ---------------------------------------------------------

    /// How much cheaper the word is made by what was chosen before (0 for a
    /// word never chosen).
    pub fn bias(&self, reading: &[char], surface: &str) -> i32 {
        self.word(reading, surface).map_or(0, |w| w.bias)
    }

    /// What the user last chose for the whole `reading`, if anything: the
    /// surface that should come first when just this reading is typed again.
    pub fn chosen(&self, reading: &[char]) -> Option<&str> {
        self.words
            .iter()
            .flat_map(|(surface, list)| list.iter().map(move |w| (surface, w)))
            .filter(|(_, w)| w.bias > 0 && w.reading == reading)
            .max_by_key(|(_, w)| w.last)
            .map(|(surface, _)| surface.as_str())
    }

    /// How often the word was committed.
    pub fn uses(&self, reading: &[char], surface: &str) -> u32 {
        self.word(reading, surface).map_or(0, |w| w.count)
    }

    /// How often the word was committed right after the word `prev`.
    pub fn uses_after(&self, prev: &str, reading: &[char], surface: &str) -> u32 {
        self.bigrams.get(prev).and_then(|list| list.iter().find(|n| n.reading == reading && n.surface == surface)).map_or(0, |n| n.count)
    }

    /// How much more likely the word is than the dictionary says, from how
    /// often it was used and how often right after the word `prev`.  In the
    /// same units as a word cost, with a ceiling on each part.
    pub fn score(&self, reading: &[char], surface: &str, prev: Option<&str>) -> i64 {
        let used = self.uses(reading, surface).min(USE_POINTS_CAP) as i64 * USE_POINT;
        let after = prev.map_or(0, |p| self.uses_after(p, reading, surface)).min(PAIR_POINTS_CAP) as i64 * PAIR_POINT;
        used + after
    }

    /// Learned words whose reading starts with `prefix` and is longer than
    /// it, as (reading, surface): words the dictionary may not rank at all.
    pub fn completions(&self, prefix: &[char]) -> Vec<(String, String)> {
        let mut found: Vec<(String, String)> = self
            .words
            .iter()
            .flat_map(|(surface, list)| list.iter().map(move |w| (surface, w)))
            .filter(|(_, w)| w.reading.len() > prefix.len() && w.reading.starts_with(prefix))
            .map(|(surface, w)| (w.reading.iter().collect::<String>(), surface.clone()))
            .collect();
        found.sort();
        found
    }

    fn word(&self, reading: &[char], surface: &str) -> Option<&WordStat> {
        self.words.get(surface)?.iter().find(|w| w.reading == reading)
    }

    // ---- learning --------------------------------------------------------

    fn word_mut(&mut self, reading: &[char], surface: &str) -> &mut WordStat {
        let list = self.words.entry(surface.to_string()).or_default();
        let at = match list.iter().position(|w| w.reading == reading) {
            Some(i) => i,
            None => {
                list.push(WordStat { reading: reading.to_vec(), bias: 0, count: 0, last: 0 });
                list.len() - 1
            }
        };
        &mut list[at]
    }

    /// The user chose `surface` for `reading` over a default that was
    /// `cost_gap` cheaper.
    pub fn choose(&mut self, reading: &[char], surface: &str, cost_gap: i32) {
        self.tick += 1;
        let tick = self.tick;
        let w = self.word_mut(reading, surface);
        w.bias = w.bias.max(cost_gap.max(0).saturating_add(BIAS_MARGIN)).clamp(BIAS_FLOOR, BIAS_CEILING);
        w.last = tick;
        self.forget_beyond_caps();
    }

    /// Another word was chosen over this one: it loses part of its bias.
    pub fn pass_over(&mut self, reading: &[char], surface: &str) {
        if let Some(w) = self.words.get_mut(surface).and_then(|list| list.iter_mut().find(|w| w.reading == reading)) {
            w.bias = (w.bias - PASS_OVER_LOSS).max(0);
        }
    }

    /// The word was committed (after the word `prev`, if there was one).
    pub fn count(&mut self, reading: &[char], surface: &str, prev: Option<&str>) {
        self.tick += 1;
        let tick = self.tick;
        let w = self.word_mut(reading, surface);
        w.count = w.count.saturating_add(1);
        w.last = tick;
        if let Some(prev) = prev {
            let list = self.bigrams.entry(prev.to_string()).or_default();
            match list.iter_mut().find(|n| n.reading == reading && n.surface == surface) {
                Some(n) => {
                    n.count = n.count.saturating_add(1);
                    n.last = tick;
                }
                None => list.push(NextStat { reading: reading.to_vec(), surface: surface.to_string(), count: 1, last: tick }),
            }
        }
        self.forget_beyond_caps();
    }

    fn forget_beyond_caps(&mut self) {
        while self.word_count() > self.caps.words {
            let oldest = self.words.iter().flat_map(|(s, list)| list.iter().enumerate().map(move |(i, w)| (w.last, s.clone(), i))).min();
            let Some((_, surface, i)) = oldest else { break };
            if let Some(list) = self.words.get_mut(&surface) {
                list.remove(i);
                if list.is_empty() {
                    self.words.remove(&surface);
                }
            }
        }
        while self.bigram_count() > self.caps.bigrams {
            let oldest = self.bigrams.iter().flat_map(|(p, list)| list.iter().enumerate().map(move |(i, n)| (n.last, p.clone(), i))).min();
            let Some((_, prev, i)) = oldest else { break };
            if let Some(list) = self.bigrams.get_mut(&prev) {
                list.remove(i);
                if list.is_empty() {
                    self.bigrams.remove(&prev);
                }
            }
        }
    }

    // ---- the file --------------------------------------------------------

    /// The history as text: one tab-separated line per word (`w`) and per
    /// word pair (`b`), in a fixed order.
    pub fn to_tsv(&self) -> String {
        let mut words: Vec<(&String, &WordStat)> = self.words.iter().flat_map(|(s, list)| list.iter().map(move |w| (s, w))).collect();
        words.sort_by(|a, b| (a.0, &a.1.reading).cmp(&(b.0, &b.1.reading)));
        let mut pairs: Vec<(&String, &NextStat)> = self.bigrams.iter().flat_map(|(p, list)| list.iter().map(move |n| (p, n))).collect();
        pairs.sort_by(|a, b| (a.0, &a.1.surface, &a.1.reading).cmp(&(b.0, &b.1.surface, &b.1.reading)));
        let mut out = format!("{FILE_HEADER}\n#tick\t{}\n", self.tick);
        for (surface, w) in words {
            let reading: String = w.reading.iter().collect();
            out.push_str(&format!("w\t{reading}\t{surface}\t{}\t{}\t{}\n", w.bias, w.count, w.last));
        }
        for (prev, n) in pairs {
            let reading: String = n.reading.iter().collect();
            out.push_str(&format!("b\t{prev}\t{reading}\t{}\t{}\t{}\n", n.surface, n.count, n.last));
        }
        out
    }

    /// Read the text written by `to_tsv`.  A line that does not parse is
    /// skipped, so a hand edit gone wrong costs that line and no more.
    pub fn from_tsv(text: &str) -> History {
        let mut h = History::new();
        let mut tick = 0u64;
        for line in text.lines() {
            let f: Vec<&str> = line.split('\t').collect();
            match f.as_slice() {
                ["#tick", t] => tick = t.parse().unwrap_or(tick),
                ["w", reading, surface, bias, count, last] if !reading.is_empty() && !surface.is_empty() => {
                    let (Ok(bias), Ok(count), Ok(last)) = (bias.parse::<i32>(), count.parse::<u32>(), last.parse::<u64>()) else { continue };
                    let reading: Vec<char> = reading.chars().collect();
                    let w = h.word_mut(&reading, surface);
                    *w = WordStat { reading, bias: bias.clamp(0, BIAS_CEILING), count, last };
                    tick = tick.max(last);
                }
                ["b", prev, reading, surface, count, last] if !prev.is_empty() && !reading.is_empty() && !surface.is_empty() => {
                    let (Ok(count), Ok(last)) = (count.parse::<u32>(), last.parse::<u64>()) else { continue };
                    h.bigrams.entry(prev.to_string()).or_default().push(NextStat { reading: reading.chars().collect(), surface: surface.to_string(), count, last });
                    tick = tick.max(last);
                }
                _ => {}
            }
        }
        h.tick = tick;
        h.forget_beyond_caps();
        h
    }
}
