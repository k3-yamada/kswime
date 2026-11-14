//! Use case orchestration: an input session that a front-end drives with
//! keystrokes and reads back as composed pieces.  Depends only on the domain
//! ports; no file, OS or UI knowledge.

use crate::application::convert::{self, SegmentPick};
use crate::application::history::{new_shared, History, SharedHistory};
use crate::application::judge::Lattice;
use crate::application::learn::Learner;
use crate::application::weights::{feat, Config, Strength, Weights, FEATURE_DOCS, FEATURE_NAMES};
use crate::domain::transliterate::{to_fullwidth_ascii, to_halfwidth_katakana};
use crate::domain::{Analysis, Candidate, Context, CorrectionStore, Knowledge, Lang, Piece, PieceSeg, SegEnd};
use std::collections::HashMap;

/// Width forms a Japanese run can take besides the converter's candidates
/// (the F8 / F9 keys of Japanese IMEs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    /// the reading in half-width katakana (F8)
    HalfKatakana,
    /// the typed keystrokes in full-width alphanumerics (F9)
    FullRoman,
}

/// Kana typed before the last Japanese run is worth predicting from: one kana
/// starts too many words to say anything.
const PREDICT_MIN_KANA: usize = 2;

/// A run of up to this many kana is remembered whole when the user chooses
/// its candidate: longer ones are sentences, which do not come again.
const CHOSEN_RUN_MAX_KANA: usize = 8;

/// A word of fewer kana is not worth remembering: it is part of a longer one
/// as often as it is a word.
const RECORD_MIN_KANA: usize = 2;

/// Predictions are picked from this many times as many cheapest words as are
/// shown, so the word before can move a cheap-but-unlikely word down.
const PREDICT_POOL_FACTOR: usize = 4;

/// What a learned word the dictionary does not list under this prefix costs,
/// before its history makes it cheaper: about an ordinary noun.
const HISTORY_ONLY_COST: i64 = 6000;

/// The surface of `form` for a run with reading `kana` typed as `typed`.
fn form_surface(form: Form, kana: &str, typed: &str) -> String {
    match form {
        Form::HalfKatakana => to_halfwidth_katakana(&kana.chars().map(convert::to_katakana).collect::<String>()),
        Form::FullRoman => to_fullwidth_ascii(typed),
    }
}

pub struct InputSession<'k> {
    kb: &'k dyn Knowledge,
    weights: Weights,
    config: Config,
    learner: Learner,
    buffer: Vec<char>,
    ctx: Context,
    /// language of the text right after the caret (host-provided)
    after_lang: Option<Lang>,
    /// per-token bias the user taught (negative favours English)
    corrections: HashMap<String, i32>,
    /// candidate choice per Japanese run, reset on buffer change
    choices: HashMap<usize, usize>,
    /// bunsetsu the user chose a surface for, per Japanese run; dropped with
    /// the choices when the buffer changes, and with a run's own entry when a
    /// whole candidate is chosen for it
    picks: HashMap<usize, Vec<SegmentPick>>,
    /// the bunsetsu whose candidates the front-end wants: (run, bunsetsu)
    seg_focus: Option<(usize, usize)>,
    /// what the user chose when words were converted (shared by every engine of a process)
    history: SharedHistory,
    /// the last content word committed, which the next one is counted after
    last_word: Option<String>,
    /// What the engine knew before the current composition taught it
    /// anything; `undo_learning` goes back to it.
    undo: Option<LearnUndo>,
    /// keystroke languages the user forced in this composition
    forced: Vec<Option<Lang>>,
    /// keystrokes moved by boundary nudges (Shift+arrow): learned once, when
    /// the composition settles, not once per key press
    nudged: Vec<bool>,
    /// a boundary adjustment is waiting to be learned
    nudge_pending: bool,
    /// bunsetsu boundaries the user forced inside a Japanese run, as keystroke
    /// positions (sorted, unique); a cut at `p` separates keystroke `p - 1`
    /// from `p`.  They stay valid while typing goes on.
    cuts: Vec<usize>,
    /// learning from accepted commits (perceptron) on/off
    pub learn_on_commit: bool,
    /// secret mode: corrections still apply to the current composition but
    /// nothing is remembered (no token memory, no weight update)
    pub learning_paused: bool,
}

impl<'k> InputSession<'k> {
    pub fn new(kb: &'k dyn Knowledge) -> Self {
        InputSession {
            kb,
            weights: Weights::default(),
            config: Config::default(),
            learner: Learner::default(),
            buffer: Vec::new(),
            ctx: Context { rid: kb.pos().bos, lang: None, after_space: false, en_run: 0 },
            after_lang: None,
            corrections: HashMap::new(),
            choices: HashMap::new(),
            picks: HashMap::new(),
            seg_focus: None,
            history: new_shared(),
            last_word: None,
            undo: None,
            forced: Vec::new(),
            nudged: Vec::new(),
            nudge_pending: false,
            cuts: Vec::new(),
            learn_on_commit: true,
            learning_paused: false,
        }
    }

    // ---- configuration --------------------------------------------------

    pub fn kb(&self) -> &'k dyn Knowledge {
        self.kb
    }

    /// Commit the composition as the text the user wanted: in each Japanese
    /// run the longest candidate that begins the text still to be matched is
    /// chosen, then everything is committed (and so learned from).  False
    /// when the text was not matched in full; what was typed is committed
    /// all the same.
    pub fn commit_as(&mut self, expected: &str) -> bool {
        let pieces = self.compose(true);
        let mut rest = expected;
        let mut matched = true;
        let mut run = 0usize;
        for p in &pieces {
            if !p.candidates.is_empty() {
                let best = p.candidates.iter().enumerate().filter(|(_, c)| !c.is_empty() && rest.starts_with(c.as_str())).max_by_key(|(_, c)| c.len());
                let Some((at, chosen)) = best else {
                    matched = false;
                    break;
                };
                self.choices.insert(run, at);
                rest = &rest[chosen.len()..];
                run += 1;
            } else if rest.starts_with(p.text.as_str()) {
                rest = &rest[p.text.len()..];
            } else {
                matched = false;
                break;
            }
        }
        self.commit();
        matched && rest.is_empty()
    }

    /// Remember what was committed: every content word is counted (after the
    /// word before it), and a word the user put in the place of the
    /// converter's own word is chosen, the converter's passed over.
    fn record_history(&mut self, pieces: &[Piece]) {
        self.mark_learning();
        let history = self.history.clone();
        let mut hist = history.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut prev = self.last_word.clone();
        for p in pieces {
            if p.lang != Lang::Ja {
                prev = None;
                continue;
            }
            let typed: Vec<char> = p.kana.chars().collect();
            let reading: Vec<char> = p.predicted_reading.as_deref().map_or_else(|| typed.clone(), |r| r.chars().collect());
            let Some(words) = convert::align_words(self.kb, &reading, &p.text) else {
                prev = None;
                continue;
            };
            // the converter's own spelling of the same reading, by kana range
            let default_words = match p.candidates.first() {
                Some(d) if *d != p.text => convert::align_words(self.kb, &typed, d),
                _ => None,
            };
            // The whole reading, as chosen: a short run is a word (or a word
            // and its particle) the user will type alone again.  The words
            // inside it cannot carry this: 案 and 石 are matched to suffix
            // entries and skipped as function words, and 紙で is cut another
            // way than the converter's 上|で.  Crediting each word inside with
            // the whole gap was tried and made things worse (a word chosen
            // once inside a longer run then won in unrelated sentences).
            if let Some(d) = p.candidates.first().filter(|d| **d != p.text && p.predicted_reading.is_none() && (RECORD_MIN_KANA..=CHOSEN_RUN_MAX_KANA).contains(&typed.len())) {
                hist.choose(&typed, &p.text, p.chosen_gap.min(i32::MAX as i64) as i32);
                hist.pass_over(&typed, d);
            }
            let mut at = 0;
            let mut default_at: Vec<(usize, usize, &convert::AlignedWord)> = Vec::new();
            if let Some(ds) = &default_words {
                let mut from = 0;
                for d in ds {
                    default_at.push((from, from + d.kana_len, d));
                    from += d.kana_len;
                }
            }
            for w in &words {
                let span = (at, at + w.kana_len);
                at = span.1;
                if self.kb.is_function(w.lid) || w.kana_len < RECORD_MIN_KANA {
                    continue;
                }
                let word_reading = &reading[span.0..span.1];
                if let Some((_, _, d)) = default_at.iter().find(|(a, b, d)| (*a, *b) == span && d.surface != w.surface) {
                    let cost_of = |s: &str| self.kb.lookup(word_reading).iter().filter(|e| e.surface == s).map(|e| e.cost as i32).min().unwrap_or(0);
                    hist.choose(word_reading, &w.surface, cost_of(&w.surface) - cost_of(&d.surface));
                    hist.pass_over(word_reading, &d.surface);
                }
                hist.count(word_reading, &w.surface, prev.as_deref());
                prev = Some(w.surface.clone());
            }
        }
        drop(hist);
        self.last_word = prev;
    }

    /// The history this session learns into and converts with.
    pub fn history(&self) -> SharedHistory {
        self.history.clone()
    }

    /// Learn into (and convert with) `history` instead: the engines of one
    /// process share a single one.
    pub fn set_history(&mut self, history: SharedHistory) {
        self.history = history;
    }

    fn lock_history(&self) -> std::sync::MutexGuard<'_, History> {
        self.history.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Replace what the session knows (a dictionary the user just edited).
    /// What was typed so far is kept and read against the new knowledge.
    pub fn set_knowledge(&mut self, kb: &'k dyn Knowledge) {
        self.kb = kb;
    }

    pub fn weights(&self) -> &Weights {
        &self.weights
    }

    pub fn weights_mut(&mut self) -> &mut Weights {
        &mut self.weights
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    pub fn config_mut(&mut self) -> &mut Config {
        &mut self.config
    }

    pub fn learner(&self) -> &Learner {
        &self.learner
    }

    pub fn learner_mut(&mut self) -> &mut Learner {
        &mut self.learner
    }

    pub fn set_strength(&mut self, s: Strength) {
        self.weights.w[feat::EN_BIAS] = s.en_bias();
    }

    /// Set a weight or a config value by name.  Returns false for unknown.
    pub fn set(&mut self, key: &str, v: f64) -> bool {
        if self.weights.set(key, v as f32) {
            return true;
        }
        match key {
            "temperature" => self.config.temperature = v,
            "use_boundary" => self.config.use_boundary = v != 0.0,
            "pending_max_len" => self.config.pending_max_len = v as usize,
            "n_best" => self.config.n_best = v as usize,
            "predict" => self.config.predict = v.max(0.0) as usize,
            "lr_indicator" => self.learner.lr_indicator = v as f32,
            "lr_cost" => self.learner.lr_cost = v as f32,
            _ => return false,
        }
        true
    }

    // ---- buffer ---------------------------------------------------------

    pub fn buffer(&self) -> &[char] {
        &self.buffer
    }

    pub fn buffer_string(&self) -> String {
        self.buffer.iter().collect()
    }

    pub fn is_empty(&self) -> bool {
        self.buffer.is_empty()
    }

    pub fn push(&mut self, c: char) {
        // A new composition: what the one before it taught is kept for good.
        if self.buffer.is_empty() {
            self.undo = None;
        }
        // Typing on ends a boundary adjustment: learn it now, once.
        self.settle_nudges();
        self.buffer.push(c);
        self.forced.push(None);
        self.nudged.push(false);
        self.choices.clear();
        self.picks.clear();
        self.seg_focus = None;
    }

    pub fn push_str(&mut self, s: &str) {
        for c in s.chars() {
            self.push(c);
        }
    }

    pub fn backspace(&mut self) -> Option<char> {
        self.choices.clear();
        self.picks.clear();
        self.seg_focus = None;
        // Backspace backs out of a boundary adjustment: the boundary returns
        // to the engine's own and nothing is learned.
        self.discard_nudges();
        self.forced.pop();
        self.nudged.pop();
        let c = self.buffer.pop();
        let len = self.buffer.len();
        self.cuts.retain(|&p| p < len);
        c
    }

    /// Whether the user changed what the engine first showed for this
    /// composition: chose another candidate (of a word or a bunsetsu), forced
    /// a language or moved a boundary.  The typing log records it, so a line
    /// accepted as shown can be told from a line the user put right.
    pub fn user_changed(&self) -> bool {
        self.choices.values().any(|&i| i > 0) || self.picks.values().any(|p| !p.is_empty()) || self.forced.iter().any(|f| f.is_some()) || !self.cuts.is_empty()
    }

    /// Replace keystrokes `[start, end)` with `text`: typing or deleting in
    /// the middle of the composition, where the front-end's caret is.  What
    /// the user forced for the keystrokes before `start` and after `end`
    /// stays with them; candidate choices start again, as after any typing.
    /// False when the range is not inside the buffer.
    pub fn splice(&mut self, start: usize, end: usize, text: &str) -> bool {
        if start > end || end > self.buffer.len() {
            return false;
        }
        if text.is_empty() {
            self.discard_nudges();
        } else {
            self.settle_nudges();
        }
        let added: Vec<char> = text.chars().collect();
        let n = added.len();
        self.forced.splice(start..end, std::iter::repeat_n(None, n));
        self.nudged.splice(start..end, std::iter::repeat_n(false, n));
        self.buffer.splice(start..end, added);
        // a cut at `p` separates keystroke `p - 1` from `p`
        let len = self.buffer.len();
        self.cuts = self.cuts.iter().filter(|&&p| p <= start || p >= end).map(|&p| if p >= end && p > start { p - (end - start) + n } else { p }).filter(|&p| p > 0 && p < len).collect();
        self.cuts.dedup();
        self.choices.clear();
        self.picks.clear();
        self.seg_focus = None;
        true
    }

    /// Force (or remove) a bunsetsu boundary before keystroke `pos` inside a
    /// Japanese run.  Returns false when `pos` is not strictly inside the
    /// buffer.  A cut that does not fall on a kana boundary of a Japanese run
    /// (inside a mora, or in English) is kept but has no effect.
    pub fn set_cut(&mut self, pos: usize, on: bool) -> bool {
        if pos == 0 || pos >= self.buffer.len() {
            return false;
        }
        match (self.cuts.binary_search(&pos), on) {
            (Err(i), true) => self.cuts.insert(i, pos),
            (Ok(i), false) => {
                self.cuts.remove(i);
            }
            _ => {}
        }
        self.choices.clear();
        self.picks.clear();
        self.seg_focus = None;
        true
    }

    pub fn cuts(&self) -> &[usize] {
        &self.cuts
    }

    /// Another reading of the keystrokes `start..end` that converts more
    /// cheaply than `kana`, the one the judge's path spelled.  None when the
    /// keys have one reading (nearly always) or `kana` is already the best.
    fn cheaper_reading(&self, start: usize, end: usize, kana: &str, left_rid: u16, eos: bool) -> Option<String> {
        let raw: String = self.buffer[start..end].iter().collect::<String>().to_ascii_lowercase();
        let readings = self.kb.romaji().convert_all(&raw);
        if readings.len() < 2 {
            return None;
        }
        let hist = self.lock_history();
        let cost = |reading: &str| {
            let chars: Vec<char> = reading.chars().collect();
            convert::convert_ranked(self.kb, &chars, left_rid, eos, 1, self.config.use_boundary, &[], &hist).first().map_or(i64::MAX, |c| c.cost)
        };
        let typed = cost(kana);
        readings.into_iter().filter(|r| r != kana).map(|r| (cost(&r), r)).filter(|(c, _)| *c < typed).min().map(|(_, r)| r)
    }

    /// The kana the keystrokes `start..end` spell, when they are a complete
    /// kana sequence (the reading of one bunsetsu, for registering a word).
    pub fn kana_of_keys(&self, start: usize, end: usize) -> Option<String> {
        if start >= end || end > self.buffer.len() {
            return None;
        }
        let raw: String = self.buffer[start..end].iter().collect();
        self.kb.romaji().convert_exact(&raw.to_ascii_lowercase())
    }

    /// The forced cuts that fall inside the Japanese run of keystrokes
    /// `start..end` (whose kana is `kana`), as kana positions.  A cut counts
    /// only where the keystrokes split into two complete kana sequences that
    /// together give `kana`: not inside a mora, and not across English.
    fn kana_cuts(&self, start: usize, end: usize, kana: &str) -> Vec<usize> {
        self.kana_splits(start, end, kana)
            .into_iter()
            .filter(|(key, _)| self.cuts.contains(key))
            .map(|(_, kana_pos)| kana_pos)
            .collect()
    }

    /// Every keystroke position inside the Japanese run `start..end` (whose
    /// kana is `kana`) where the run splits into two complete kana sequences
    /// that together give `kana`, with the kana count to its left.  Where two
    /// positions leave the same kana count (`nn` for ん), the later one wins,
    /// so a boundary sits after the whole of the mora.
    fn kana_splits(&self, start: usize, end: usize, kana: &str) -> Vec<(usize, usize)> {
        let table = self.kb.romaji();
        let mut splits: Vec<(usize, usize)> = Vec::new();
        for p in start + 1..end {
            let left: String = self.buffer[start..p].iter().collect();
            let right: String = self.buffer[p..end].iter().collect();
            // either side may hold an `nn` with two readings; the run's kana says which
            let rights = table.convert_all(&right);
            let Some(l) = table.convert_all(&left).into_iter().find(|l| rights.iter().any(|r| kana.strip_prefix(l.as_str()) == Some(r.as_str()))) else {
                continue;
            };
            let kana_pos = l.chars().count();
            match splits.last_mut() {
                Some(last) if last.1 == kana_pos => last.0 = p,
                _ => splits.push((p, kana_pos)),
            }
        }
        splits
    }

    /// The bunsetsu ends of a Japanese piece's selected candidate as keystroke
    /// positions.  When a bunsetsu end falls where the keystrokes cannot be
    /// split into kana, the whole run is reported as one bunsetsu.
    fn piece_segs(&self, start: usize, end: usize, kana: &str, ends: &[SegEnd]) -> Vec<PieceSeg> {
        let total = kana.chars().count();
        let splits = self.kana_splits(start, end, kana);
        let mut segs: Vec<PieceSeg> = Vec::new();
        for se in ends {
            let key_end = if se.kana >= total { Some(end) } else { splits.iter().find(|s| s.1 == se.kana).map(|s| s.0) };
            match key_end {
                Some(key_end) => segs.push(PieceSeg { key_end, chars: se.chars }),
                None => return ends.last().map(|l| vec![PieceSeg { key_end: end, chars: l.chars }]).unwrap_or_default(),
            }
        }
        segs
    }

    /// Move the forced boundary at keystroke `pos` of a Japanese run by one
    /// kana, forward or back, and return its new position.  A boundary that
    /// came from the grammar (not a forced cut) is "moved" by forcing a cut at
    /// the new position.  `None` when `pos` is not inside a Japanese run, or
    /// when there is no kana left to step to.
    pub fn step_cut(&mut self, pos: usize, forward: bool) -> Option<usize> {
        let pieces = self.compose(true);
        let piece = pieces.iter().find(|p| p.lang == Lang::Ja && p.start <= pos && pos <= p.end)?;
        let keys = self.kana_splits(piece.start, piece.end, &piece.kana).into_iter().map(|s| s.0);
        let target = if forward { keys.filter(|&k| k > pos).min() } else { keys.filter(|&k| k < pos).max() }?;
        self.set_cut(pos, false);
        self.set_cut(target, true);
        Some(target)
    }

    pub fn clear(&mut self) {
        self.buffer.clear();
        self.forced.clear();
        self.nudged.clear();
        self.nudge_pending = false;
        self.cuts.clear();
        self.choices.clear();
        self.picks.clear();
        self.seg_focus = None;
    }

    // ---- context --------------------------------------------------------

    /// Seed grammar context from the text before the caret.
    pub fn set_context_from_text(&mut self, before: &str) {
        let trimmed = before.trim_end();
        let after_space = before.len() != trimmed.len();
        let lang = match trimmed.chars().last() {
            None => None,
            Some(c) if c.is_ascii_alphabetic() => Some(Lang::En),
            Some(c) if is_japanese_char(c) => Some(Lang::Ja),
            Some(_) => None,
        };
        // no text before the caret means a new field or paragraph: the word
        // committed before it no longer precedes what is typed next
        if trimmed.is_empty() {
            self.last_word = None;
        }
        let pos = self.kb.pos();
        let rid = if lang.is_some() { pos.noun_general } else { pos.bos };
        let mut en_run: u8 = 0;
        for w in trimmed.split_whitespace().rev() {
            if w.chars().all(|c| c.is_ascii_alphabetic() || c == '\'') {
                en_run = (en_run + 1).min(2);
            } else {
                break;
            }
        }
        self.ctx = Context { rid, lang, after_space, en_run };
    }

    /// Text right after the caret (the first non-space character decides).
    pub fn set_context_after(&mut self, after: &str) {
        self.after_lang = match after.trim_start().chars().next() {
            Some(c) if c.is_ascii_alphabetic() => Some(Lang::En),
            Some(c) if is_japanese_char(c) => Some(Lang::Ja),
            _ => None,
        };
    }

    pub fn reset_context(&mut self) {
        self.ctx = Context { rid: self.kb.pos().bos, lang: None, after_space: false, en_run: 0 };
        self.after_lang = None;
        self.last_word = None;
    }

    pub fn context(&self) -> Context {
        self.ctx
    }

    // ---- judging --------------------------------------------------------

    fn lattice(&self, allow_pending: bool) -> Lattice<'_> {
        Lattice::build(self.kb, &self.weights, &self.config, &self.buffer, self.ctx, self.after_lang, &self.corrections, allow_pending)
    }

    fn judge(&self, allow_pending: bool) -> Analysis {
        let lat = self.lattice(allow_pending);
        if self.forced.iter().any(|f| f.is_some()) {
            if let Some(a) = lat.analyze_with_labels(&self.forced) {
                let mut a = a;
                // posteriors for a forced path: the free analysis' values
                a.p_en = lat.analyze().p_en;
                return a;
            }
        }
        lat.analyze()
    }

    /// Judge the buffer as it is being typed (a short tail may stay undecided).
    pub fn analyze(&self) -> Analysis {
        self.judge(true)
    }

    /// Judge the buffer as finished input.
    pub fn analyze_final(&self) -> Analysis {
        self.judge(false)
    }

    // ---- composing ------------------------------------------------------

    /// The composition to show.  While typing (`final_input == false`) it is
    /// the same text Enter would commit: the screen never shows one
    /// judgement and inserts another.  Only the styling differs: a short
    /// last word is marked tentative, because the next keystroke may change it.
    pub fn compose(&self, final_input: bool) -> Vec<Piece> {
        if final_input {
            let a = self.analyze_final();
            self.compose_from(&a)
        } else {
            self.compose_typing().1
        }
    }

    /// `compose(false)` with the analysis it was built from.
    ///
    /// It used to be built from `analyze()`, whose undecided tail swallowed
    /// the last few keystrokes and drew them as a placeholder (kana after
    /// Japanese, as typed after English).  The placeholder and the committed
    /// text differed on the last word of many inputs (漫画をよむ on screen,
    /// 漫画を読む inserted; して on screen, site inserted).  `analyze()` stays
    /// for callers that want the undecided tail itself.
    pub fn compose_typing(&self) -> (Analysis, Vec<Piece>) {
        let a = self.analyze_final();
        let mut pieces = self.compose_from(&a);
        let n = self.buffer.len();
        if let Some(p) = pieces.last_mut() {
            if p.lang != Lang::Neutral && p.end == n && p.end - p.start <= self.config.pending_max_len {
                p.confidence = p.confidence.max(1);
            }
        }
        (a, pieces)
    }

    pub fn compose_from(&self, a: &Analysis) -> Vec<Piece> {
        let pos = self.kb.pos();
        let mut pieces: Vec<Piece> = Vec::new();
        let mut prev_lang = self.ctx.lang;
        let mut prev_rid = self.ctx.rid;
        let mut run_index = 0usize;
        let segs = &a.segments;
        let confidence = |start: usize, end: usize| -> u8 {
            if a.p_en.is_empty() {
                return 0;
            }
            let worst = a.p_en[start..end].iter().map(|p| (p - 0.5).abs()).fold(0.5, f64::min);
            if worst >= 0.4 { 0 } else if worst >= 0.2 { 1 } else { 2 }
        };
        // Punctuation follows the sentence, not the word before it: in a
        // Japanese sentence an English noun is still followed by 、。
        // (cpu、メモリ).  A sentence is Japanese when the text before the
        // caret or any decided span in the buffer is Japanese.
        let sentence_ja = self.ctx.lang == Some(Lang::Ja) || segs.iter().any(|s| s.lang == Lang::Ja && !s.pending);
        let mut i = 0;
        while i < segs.len() {
            let s = &segs[i];
            match s.lang {
                Lang::Ja => {
                    let start = s.start;
                    let mut end = s.end;
                    let mut kana = s.text.clone();
                    let mut j = i + 1;
                    while j < segs.len() && segs[j].lang == Lang::Ja {
                        kana.push_str(&segs[j].text);
                        end = segs[j].end;
                        j += 1;
                    }
                    let eos = j >= segs.len();
                    // The keys may spell more than one reading (`nn` before a
                    // vowel: げんいん / げんにん).  The judge decides the
                    // language; which reading is meant is the converter's
                    // call, by what each reading converts to.
                    if let Some(better) = self.cheaper_reading(start, end, &kana, prev_rid, eos) {
                        kana = better;
                    }
                    let kana_chars: Vec<char> = kana.chars().collect();
                    let kana_cuts = self.kana_cuts(start, end, &kana);
                    let mut cands = {
                        let hist = self.lock_history();
                        convert::convert_ranked(self.kb, &kana_chars, prev_rid, eos, self.config.n_best, self.config.use_boundary, &kana_cuts, &hist)
                    };
                    // What the user last chose for exactly this reading comes
                    // first, whatever stands before it: a word typed on its
                    // own (いし, かみで) has no company to tell 石 from 医師,
                    // and the choice must not have to be made twice.
                    {
                        let hist = self.lock_history();
                        if let Some(at) = hist.chosen(&kana_chars).and_then(|s| cands.iter().position(|c| c.surface == s)) {
                            let chosen = cands.remove(at);
                            cands.insert(0, chosen);
                        }
                    }
                    if eos && kana_chars.len() >= PREDICT_MIN_KANA && self.config.predict > 0 {
                        self.insert_predictions(&mut cands, &kana_chars, prev_rid);
                    }
                    let mut candidates: Vec<String> = cands.iter().map(|c| c.surface.clone()).collect();
                    // the F8 / F9 forms follow the converter's own candidates
                    let typed: String = self.buffer[start..end].iter().collect();
                    for form in [Form::HalfKatakana, Form::FullRoman] {
                        let surface = form_surface(form, &kana, &typed);
                        if !candidates.contains(&surface) {
                            candidates.push(surface);
                        }
                    }
                    let selected = self.choices.get(&run_index).copied().unwrap_or(0).min(candidates.len() - 1);
                    // a width form is one bunsetsu, like the plain kana candidates
                    let one_bunsetsu = [SegEnd { kana: kana_chars.len(), chars: candidates[selected].chars().count() }];
                    // bunsetsu the user re-chose replace theirs in the selected candidate
                    let picked = cands.get(selected).zip(self.picks.get(&run_index)).map(|(c, p)| convert::with_picks(c, p));
                    let shown: Option<&Candidate> = picked.as_ref().or(cands.get(selected));
                    let ends: &[SegEnd] = shown.map_or(&one_bunsetsu, |c| &c.segs);
                    let seg_ends = self.piece_segs(start, end, &kana, ends);
                    let text = shown.map_or_else(|| candidates[selected].clone(), |c| c.surface.clone());
                    let predicted_reading = shown.and_then(|c| c.reading.clone());
                    let (seg_candidates, seg_selected, seg_kana) = match (self.seg_focus, shown) {
                        (Some((run, k)), Some(c)) if run == run_index && c.segs.len() > 1 => {
                            self.focused_segment_choices(c, k, &kana_chars, prev_rid, eos)
                        }
                        _ => (Vec::new(), 0, (0, 0)),
                    };
                    let chosen_gap = match (cands.first(), cands.get(selected)) {
                        (Some(best), Some(chosen)) if selected > 0 => (chosen.cost - best.cost).max(0),
                        _ => 0,
                    };
                    pieces.push(Piece {
                        lang: Lang::Ja,
                        start,
                        end,
                        text,
                        kana,
                        candidates,
                        selected,
                        pending: false,
                        confidence: confidence(start, end),
                        segs: seg_ends,
                        seg_candidates,
                        seg_selected,
                        seg_kana,
                        predicted_reading,
                        chosen_gap,
                    });
                    prev_lang = Some(Lang::Ja);
                    prev_rid = pos.noun_general;
                    run_index += 1;
                    i = j;
                    continue;
                }
                Lang::En => {
                    let mut p = Piece::simple(Lang::En, s.start, s.end, s.text.clone(), false);
                    p.confidence = if s.identifier { 0 } else { confidence(s.start, s.end) };
                    // an English word's katakana forms are its candidates
                    // (commit → コミット), so the user can pick the loanword
                    // spelling without retyping
                    if !s.identifier {
                        let lower = s.text.to_ascii_lowercase();
                        let mut cands = vec![s.text.clone()];
                        for k in self.kb.katakana_for_english(&lower).iter().take(2) {
                            cands.push(k.to_string());
                        }
                        if cands.len() > 1 {
                            let selected = self.choices.get(&run_index).copied().unwrap_or(0).min(cands.len() - 1);
                            p.text = cands[selected].clone();
                            p.candidates = cands;
                            p.selected = selected;
                        }
                    }
                    if !p.candidates.is_empty() {
                        run_index += 1;
                    }
                    pieces.push(p);
                    prev_lang = Some(Lang::En);
                    prev_rid = s.rid;
                }
                Lang::Neutral => {
                    let text = if s.pending {
                        if prev_lang != Some(Lang::En) { self.kana_of_tail(&s.text) } else { s.text.clone() }
                    } else {
                        // decimal points and digit groups (10.5, 1,000) stay
                        let between_digits = matches!(s.text.as_str(), "." | ",")
                            && i > 0
                            && segs[i - 1].text.chars().last().is_some_and(|c| c.is_ascii_digit())
                            && segs.get(i + 1).is_some_and(|n| n.text.starts_with(|c: char| c.is_ascii_digit()));
                        if !between_digits && (sentence_ja || prev_lang != Some(Lang::En)) {
                            japanese_symbol(&s.text).unwrap_or_else(|| s.text.clone())
                        } else {
                            s.text.clone()
                        }
                    };
                    if s.text.chars().all(|c| c.is_ascii_digit()) {
                        prev_rid = pos.noun_number;
                    }
                    let mut p = Piece::simple(Lang::Neutral, s.start, s.end, text, s.pending);
                    p.confidence = if s.pending { 2 } else { 0 };
                    pieces.push(p);
                }
            }
            i += 1;
        }
        pieces
    }

    fn kana_of_tail(&self, raw: &str) -> String {
        let lower = raw.to_ascii_lowercase();
        let pts = self.kb.romaji().parse_points(lower.as_bytes(), lower.len());
        match pts.last() {
            Some(pt) => {
                let mut t: String = pt.kana.iter().collect();
                t.push_str(&raw[pt.end..]);
                t
            }
            None => raw.to_string(),
        }
    }

    pub fn render(&self, pieces: &[Piece]) -> String {
        pieces.iter().map(|p| p.text.as_str()).collect()
    }

    /// One line per non-neutral segment saying which features decided it.
    pub fn explain(&self, a: &Analysis) -> Vec<String> {
        let mut out = Vec::new();
        for s in &a.segments {
            if s.lang == Lang::Neutral {
                continue;
            }
            let raw: String = self.buffer[s.start..s.end].iter().collect();
            let what = match (s.lang, s.identifier, s.oov) {
                (_, true, _) => "識別子（@ / : _ や数字を含む語）".to_string(),
                (Lang::En, _, false) => "英語辞書にある語".to_string(),
                (Lang::En, _, true) => "辞書になく、英語の綴りとして読める".to_string(),
                (Lang::Ja, _, false) => format!("日本語辞書の読み「{}」", s.text),
                (Lang::Ja, _, true) => format!("辞書にないかな列「{}」", s.text),
                _ => String::new(),
            };
            out.push(format!("{raw} → {what}（語 {} ＋ 接続 {}）", s.base_cost, s.trans_cost));
        }
        out
    }

    /// Features of the best path with non-zero contribution, largest first.
    pub fn feature_report(&self, a: &Analysis) -> Vec<(String, f32, f32)> {
        let mut v: Vec<(String, f32, f32)> = a
            .features
            .iter()
            .enumerate()
            .filter(|(_, f)| **f != 0.0)
            .map(|(k, f)| (FEATURE_NAMES[k].to_string(), *f, self.weights.w[k] * f))
            .collect();
        v.sort_by(|a, b| b.2.abs().total_cmp(&a.2.abs()));
        v
    }

    pub fn feature_doc(name: &str) -> Option<&'static str> {
        FEATURE_NAMES.iter().position(|n| n.eq_ignore_ascii_case(name)).map(|i| FEATURE_DOCS[i])
    }

    /// Cycle the candidate of the `run`-th piece that has candidates
    /// (Japanese runs and English words; negative = from the end).
    pub fn next_candidate(&mut self, run: isize, step: isize) -> bool {
        let pieces = self.compose(true);
        let runs: Vec<&Piece> = pieces.iter().filter(|p| !p.candidates.is_empty()).collect();
        if runs.is_empty() {
            return false;
        }
        let idx = if run < 0 { runs.len() as isize + run } else { run } as usize;
        let Some(p) = runs.get(idx) else { return false };
        let n = p.candidates.len() as isize;
        let cur = self.choices.get(&idx).copied().unwrap_or(0) as isize;
        self.choices.insert(idx, (((cur + step) % n + n) % n) as usize);
        self.picks.remove(&idx);
        true
    }

    /// Put the dictionary's longer words that start with `kana` right after
    /// the best candidate, as one-bunsetsu candidates of the typed span.
    fn insert_predictions(&self, cands: &mut Vec<Candidate>, kana: &[char], run_left_rid: u16) {
        let Some(best) = cands.first() else { return };
        // the last bunsetsu of the best candidate is the word being typed;
        // what came before it stays as it is
        let Some(last) = best.segs.last() else { return };
        let before = best.segs.len().checked_sub(2).map_or(SegEnd { kana: 0, chars: 0 }, |i| best.segs[i]);
        if last.kana != kana.len() || last.kana - before.kana < PREDICT_MIN_KANA {
            return;
        }
        let head: String = best.surface.chars().take(before.chars).collect();
        let head_segs: Vec<SegEnd> = best.segs[..best.segs.len() - 1].to_vec();
        // rank a wider pool by what the word costs after the word before it,
        // then keep the first few; the word before the run's first bunsetsu
        // is the run's own context, inside a run it is unknown (any noun)
        let left_rid = if before.kana == 0 { run_left_rid } else { self.kb.pos().noun_general };
        // the word before is known only for the run's first bunsetsu: the last one committed
        let prev = if before.kana == 0 { self.last_word.as_deref() } else { None };
        let prefix = &kana[before.kana..];
        let noun = self.kb.pos().noun_general;
        let hist = self.lock_history();
        // (rank, surface, reading): the dictionary's words by what they cost, the
        // learned words of the user too, each made cheaper by how often it was used
        let mut pool: Vec<(i64, String, String)> = self
            .kb
            .completions(prefix, self.config.predict * PREDICT_POOL_FACTOR)
            .into_iter()
            .map(|c| {
                let reading: Vec<char> = c.reading.chars().collect();
                let rank = c.entry.cost as i64 + self.kb.connection(left_rid, c.entry.lid) as i64 - hist.score(&reading, c.entry.surface, prev);
                (rank, c.entry.surface.to_string(), c.reading)
            })
            .collect();
        for (reading, surface) in hist.completions(prefix) {
            if pool.iter().any(|(_, s, _)| *s == surface) {
                continue;
            }
            let chars: Vec<char> = reading.chars().collect();
            let rank = HISTORY_ONLY_COST + self.kb.connection(left_rid, noun) as i64 - hist.score(&chars, &surface, prev);
            pool.push((rank, surface, reading));
        }
        drop(hist);
        pool.sort();
        pool.truncate(self.config.predict);
        let predicted: Vec<Candidate> = pool
            .into_iter()
            .map(|(_, surface, reading)| {
                let word_chars = surface.chars().count();
                (format!("{head}{surface}"), word_chars, reading)
            })
            .filter(|(surface, _, _)| !cands.iter().any(|k| &k.surface == surface))
            .map(|(surface, word_chars, word_reading)| {
                let mut segs = head_segs.clone();
                segs.push(SegEnd { kana: kana.len(), chars: before.chars + word_chars });
                let reading = format!("{}{word_reading}", kana[..before.kana].iter().collect::<String>());
                Candidate { surface, cost: i64::MAX / 2, segs, reading: Some(reading) }
            })
            .collect();
        let at = 1.min(cands.len());
        cands.splice(at..at, predicted);
    }

    /// Candidates of bunsetsu `k` of `shown`, the candidate on display, with
    /// the one on display marked and the bunsetsu's kana range.
    fn focused_segment_choices(&self, shown: &Candidate, k: usize, kana: &[char], run_left_rid: u16, run_eos: bool) -> (Vec<String>, usize, (usize, usize)) {
        let last = shown.segs.len() - 1;
        let k = k.min(last);
        let kana_from = if k == 0 { 0 } else { shown.segs[k - 1].kana };
        let kana_to = shown.segs[k].kana;
        let left_rid = if k == 0 { run_left_rid } else { self.kb.pos().noun_general };
        let hist = self.lock_history();
        let mut list = convert::segment_choices(self.kb, &kana[kana_from..kana_to], left_rid, run_eos && k == last, self.config.use_boundary, &hist);
        drop(hist);
        let chars: Vec<char> = shown.surface.chars().collect();
        let chars_from = if k == 0 { 0 } else { shown.segs[k - 1].chars };
        let current: String = chars[chars_from..shown.segs[k].chars].iter().collect();
        let at = match list.iter().position(|s| *s == current) {
            Some(i) => i,
            None => {
                list.insert(0, current);
                0
            }
        };
        (list, at, (kana_from, kana_to))
    }

    /// Tell the session which bunsetsu the front-end is on: the pieces then
    /// carry that bunsetsu's own candidates (`seg_candidates`).
    pub fn set_segment_focus(&mut self, run: usize, seg: usize) {
        self.seg_focus = Some((run, seg));
    }

    /// Show `index` of the focused bunsetsu's candidates in place of its
    /// surface, leaving the rest of the run as it is.  False when that
    /// bunsetsu has no such candidate.
    pub fn select_segment_candidate(&mut self, run: usize, seg: usize, index: usize) -> bool {
        self.seg_focus = Some((run, seg));
        let pieces = self.compose(true);
        let Some(p) = pieces.iter().filter(|p| !p.candidates.is_empty()).nth(run) else { return false };
        let Some(surface) = p.seg_candidates.get(index) else { return false };
        let pick = SegmentPick { kana: p.seg_kana, surface: surface.clone() };
        let list = self.picks.entry(run).or_default();
        list.retain(|q| q.kana != pick.kana);
        list.push(pick);
        true
    }

    /// Step the focused bunsetsu through its candidates, wrapping round.
    pub fn next_segment_candidate(&mut self, run: usize, seg: usize, step: isize) -> bool {
        self.seg_focus = Some((run, seg));
        let pieces = self.compose(true);
        let Some(p) = pieces.iter().filter(|p| !p.candidates.is_empty()).nth(run) else { return false };
        let n = p.seg_candidates.len() as isize;
        if n == 0 {
            return false;
        }
        let next = (((p.seg_selected as isize + step) % n + n) % n) as usize;
        self.select_segment_candidate(run, seg, next)
    }

    /// Select the width `form` of the `run`-th piece that has candidates.
    /// False when that piece is not a Japanese run.
    pub fn select_form(&mut self, run: isize, form: Form) -> bool {
        let pieces = self.compose(true);
        let runs: Vec<&Piece> = pieces.iter().filter(|p| !p.candidates.is_empty()).collect();
        let idx = if run < 0 { runs.len() as isize + run } else { run } as usize;
        let Some(p) = runs.get(idx).filter(|p| p.lang == Lang::Ja) else { return false };
        let typed: String = self.buffer[p.start..p.end].iter().collect();
        let surface = form_surface(form, &p.kana, &typed);
        match p.candidates.iter().position(|c| *c == surface) {
            Some(index) => {
                self.choices.insert(idx, index);
                self.picks.remove(&idx);
                true
            }
            None => false,
        }
    }

    pub fn select_candidate(&mut self, run: isize, index: usize) -> bool {
        let pieces = self.compose(true);
        let runs: Vec<&Piece> = pieces.iter().filter(|p| !p.candidates.is_empty()).collect();
        let idx = if run < 0 { runs.len() as isize + run } else { run } as usize;
        match runs.get(idx) {
            Some(p) if index < p.candidates.len() => {
                self.choices.insert(idx, index);
                self.picks.remove(&idx);
                true
            }
            _ => false,
        }
    }

    // ---- learning -------------------------------------------------------

    /// The user corrected a token's language: remember the token and move
    /// the weights towards the corrected path.
    pub fn feedback(&mut self, token: &str, lang: Lang) {
        self.choices.clear();
        self.picks.clear();
        self.seg_focus = None;
        if self.learning_paused {
            return;
        }
        self.mark_learning();
        let e = self.corrections.entry(token.to_ascii_lowercase()).or_insert(0);
        match lang {
            Lang::En => *e = (*e - 2500).max(-7500),
            Lang::Ja => *e = (*e + 2500).min(7500),
            Lang::Neutral => {}
        }
        self.choices.clear();
        self.picks.clear();
        self.seg_focus = None;
    }

    /// Force the language of keystrokes [start, end) for this composition
    /// (what F6/F10 do), learn from it, and return the forced token.
    pub fn force_language(&mut self, start: usize, end: usize, lang: Lang) -> String {
        let raw: String = self.buffer[start..end].iter().collect();
        let predicted = self.lattice(false).analyze();
        let before = self.forced.clone();
        for k in start..end.min(self.forced.len()) {
            self.forced[k] = Some(lang);
        }
        // The keystrokes cannot be read in that language at all (`ok` as
        // Japanese): the display would not change, so nothing is forced and
        // nothing is learned.  A correction that had no effect must not stay
        // in the memory.
        if self.lattice(false).analyze_with_labels(&self.forced).is_none() {
            self.forced = before;
            return raw;
        }
        for k in start..end.min(self.nudged.len()) {
            // This word is learned right now; it is not a pending nudge too.
            self.nudged[k] = false;
        }
        self.nudge_pending = self.nudged.iter().any(|&n| n);
        self.feedback(&raw, lang);
        if self.learning_paused {
            return raw;
        }
        if let Some(gold) = self.lattice(false).analyze_with_labels(&self.forced) {
            self.learner.update(&mut self.weights, &predicted.features, &gold.features);
        }
        raw
    }

    /// Move a language boundary for this composition without learning (what
    /// Shift+Left/Right do, one keystroke per press).  Learning from a
    /// half-finished adjustment teaches fragments ("e", "ex", "exc", …) and
    /// pushes the weights once per key press, so the learning is deferred to
    /// `settle_nudges`: once, on the final range.
    pub fn nudge_language(&mut self, start: usize, end: usize, lang: Lang) {
        debug_assert_eq!(self.forced.len(), self.nudged.len());
        // A panic here would abort the host process (extern "C"), so the bound
        // does not rely on the three vectors staying the same length.
        for k in start..end.min(self.forced.len()).min(self.nudged.len()) {
            self.forced[k] = Some(lang);
            // In secret mode the boundary still moves, but nothing is marked
            // for learning, so it can never leak into a later settle.
            self.nudged[k] = !self.learning_paused;
        }
        self.nudge_pending = self.nudged.iter().any(|&n| n);
        self.choices.clear();
        self.picks.clear();
        self.seg_focus = None;
    }

    /// Learn the boundary adjustments made since the last settle, once.
    ///
    /// * Memory: the words the adjustment ended on (a whole piece whose
    ///   language is the one the user asked for), never the fragments passed
    ///   on the way, and nothing for a keystroke that could not change language.
    /// * Weights: one perceptron step from the free prediction to the path
    ///   that carries only the nudged keystrokes' labels, so another forced
    ///   word (F6/F10, already learned) or a private one is not counted again.
    ///
    /// In secret mode nothing is learned and the pending adjustment is dropped.
    fn settle_nudges(&mut self) {
        if !self.nudge_pending {
            return;
        }
        self.nudge_pending = false;
        if self.learning_paused {
            self.discard_nudges();
            return;
        }
        self.mark_learning();
        let predicted = self.lattice(false).analyze();
        let labels: Vec<Option<Lang>> =
            self.forced.iter().zip(&self.nudged).map(|(lang, &nudged)| if nudged { *lang } else { None }).collect();
        // No path carries these labels (the display did not change): there is
        // nothing to learn, so remember nothing either.
        if self.lattice(false).analyze_with_labels(&labels).is_none() {
            self.nudged.iter_mut().for_each(|n| *n = false);
            return;
        }
        let mut remembered: Vec<(usize, usize)> = Vec::new();
        for piece in self.compose(true) {
            let moved = (piece.start..piece.end).any(|k| self.nudged.get(k) == Some(&true) && labels[k] == Some(piece.lang));
            if moved && piece.lang != Lang::Neutral && !remembered.contains(&(piece.start, piece.end)) {
                remembered.push((piece.start, piece.end));
                let raw: String = self.buffer[piece.start..piece.end].iter().collect();
                self.feedback(&raw, piece.lang);
            }
        }
        self.nudged.iter_mut().for_each(|n| *n = false);
        if let Some(gold) = self.lattice(false).analyze_with_labels(&labels) {
            self.learner.update(&mut self.weights, &predicted.features, &gold.features);
        }
    }

    /// Back out of the pending boundary adjustment: the boundary returns to
    /// the engine's own and nothing is learned.
    fn discard_nudges(&mut self) {
        for k in 0..self.nudged.len().min(self.forced.len()) {
            if self.nudged[k] {
                self.forced[k] = None;
                self.nudged[k] = false;
            }
        }
        self.nudge_pending = false;
    }

    /// Drop everything learned-but-not-yet-applied (a boundary adjustment in
    /// progress).  The host calls this when it erases the learned data, so
    /// that an operation begun before the erase does not repopulate it.
    pub fn discard_pending_learning(&mut self) {
        self.discard_nudges();
    }

    /// Flip the language of the last decided token (a whole Japanese run or
    /// an English word), learning from it.
    pub fn toggle_last_language(&mut self) -> Option<(String, Lang)> {
        let pieces = self.compose(true);
        let last = pieces.iter().rev().find(|p| p.lang != Lang::Neutral)?;
        let want = if last.lang == Lang::Ja { Lang::En } else { Lang::Ja };
        let (start, end) = (last.start, last.end);
        let raw = self.force_language(start, end, want);
        Some((raw, want))
    }

    pub fn corrections(&self) -> Vec<(String, i32)> {
        let mut v: Vec<(String, i32)> = self.corrections.iter().map(|(k, v)| (k.clone(), *v)).collect();
        v.sort();
        v
    }

    pub fn clear_corrections(&mut self) {
        self.corrections.clear();
    }

    pub fn load_corrections(&mut self, store: &dyn CorrectionStore) {
        for (k, v) in store.load() {
            self.corrections.insert(k, v);
        }
    }

    pub fn save_corrections(&self, store: &dyn CorrectionStore) -> Result<(), String> {
        store.save(&self.corrections())
    }

    /// Learn from a known gold rendering of the current buffer (used by the
    /// evaluator and the replay tool).  Returns true when weights changed.
    pub fn learn_from_expected(&mut self, expected: &str) -> bool {
        if self.learning_paused {
            return false;
        }
        let lat = self.lattice(false);
        let Some(gold) = lat.analyze_matching(expected) else { return false };
        let predicted = lat.analyze();
        if gold.segments.iter().map(|s| (s.start, s.end, s.lang)).eq(predicted.segments.iter().map(|s| (s.start, s.end, s.lang))) {
            return false;
        }
        self.mark_learning();
        self.learner.update(&mut self.weights, &predicted.features, &gold.features)
    }

    // ---- taking learning back -------------------------------------------

    /// Keep what the engine knows now, before the current composition
    /// teaches it something (the first time only: the state to go back to is
    /// the one before the composition's first lesson).
    fn mark_learning(&mut self) {
        if self.undo.is_none() {
            let history = self.lock_history().clone();
            self.undo = Some(LearnUndo { corrections: self.corrections.clone(), weights: self.weights.clone(), history });
        }
    }

    /// Take back everything learned since the current composition began:
    /// the corrected languages (F6/F10, moved boundaries), the weights they
    /// moved and, after a commit, the words the commit counted.  The host
    /// calls it when the user gives a composition up (Esc) or deletes what
    /// was just committed: what the user did not stand by is not a lesson.
    /// It works until the next composition begins; false when there is
    /// nothing to take back.
    pub fn undo_learning(&mut self) -> bool {
        self.discard_nudges();
        let Some(undo) = self.undo.take() else { return false };
        // the strength setting lives among the weights and is not learned
        let en_bias = self.weights.w[feat::EN_BIAS];
        self.corrections = undo.corrections;
        self.weights = undo.weights;
        self.weights.w[feat::EN_BIAS] = en_bias;
        *self.lock_history() = undo.history;
        self.choices.clear();
        self.picks.clear();
        self.seg_focus = None;
        true
    }

    // ---- commit ---------------------------------------------------------

    /// Return the composed pieces, clear the buffer and carry the grammar
    /// state over.  A language the user forced with `force_language` (F6/F10)
    /// has already been learned; a boundary adjusted with `nudge_language`
    /// (Shift+arrow) is learned here, once.  An accepted composition teaches
    /// nothing else.
    pub fn commit(&mut self) -> Vec<Piece> {
        self.settle_nudges();
        let a = self.analyze_final();
        let pieces = self.compose_from(&a);
        if !self.learning_paused {
            self.record_history(&pieces);
        }
        if !self.buffer.is_empty() {
            self.ctx = a.end_context;
        }
        self.buffer.clear();
        self.forced.clear();
        self.nudged.clear();
        self.cuts.clear();
        self.choices.clear();
        self.picks.clear();
        self.seg_focus = None;
        self.after_lang = None;
        pieces
    }
}

/// What `undo_learning` restores.
struct LearnUndo {
    corrections: HashMap<String, i32>,
    weights: Weights,
    history: History,
}

fn is_japanese_char(c: char) -> bool {
    matches!(c as u32, 0x3040..=0x30FF | 0x4E00..=0x9FFF | 0x3000..=0x303F | 0xFF01..=0xFF60)
}

fn japanese_symbol(s: &str) -> Option<String> {
    Some(
        match s {
            "." => "。",
            "," => "、",
            "!" => "！",
            "?" => "？",
            "~" => "～",
            "[" => "「",
            "]" => "」",
            "(" => "（",
            ")" => "）",
            _ => return None,
        }
        .to_string(),
    )
}
