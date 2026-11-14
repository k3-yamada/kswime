//! Use case: convert a Japanese kana run to kanji.
//!
//! A plain word lattice over the kana string with Mozc's class-conditional
//! word costs and POS bigram, decoded with an N-best Viterbi so the user can
//! cycle through alternatives.  Unknown kana are passed through as single
//! characters at a high cost.

use crate::domain::transliterate::loose_key;
use crate::application::cues;
use crate::application::history::History;
use crate::domain::{Candidate, Knowledge, SegEnd};
use std::collections::HashMap;


/// A hypothesis stored on a lattice node: total cost and back-pointer
/// (previous node index, previous hypothesis rank, entry index or None for
/// a pass-through char).
#[derive(Clone, Copy)]
struct Hyp<'s> {
    cost: i64,
    rid: u16,
    prev_node: usize,
    prev_rank: usize,
    surface: Option<&'s str>,
    /// kana span length
    span: usize,
    /// this word opens a bunsetsu (sentence start, a grammar boundary, or a
    /// forced cut)
    starts_seg: bool,
}

const UNKNOWN_CHAR_COST: i64 = 9000;
/// Extra cost of rendering a katakana reading as its English spelling
/// (so カタカナ stays the default and the English form is a candidate).
const LOAN_ENGLISH_COST: i64 = 2500;
/// Longest kana span looked up in the loanword bridge.
const LOAN_MAX_KANA: usize = 12;
/// Paths decoded per bunsetsu when looking for its own alternatives.
const SEGMENT_ALT_N_BEST: usize = 4;
/// Alternatives kept per bunsetsu.
const SEGMENT_ALT_PER_SEG: usize = 3;
/// Bunsetsu alternatives offered after the whole-run candidates.
const SEGMENT_ALT_MAX: usize = 16;
/// Surfaces decoded for the focused bunsetsu's own candidate list.
const SEGMENT_CHOICES_N_BEST: usize = 12;

/// Convert `kana` to its N best surface strings.  `left_rid` is the POS of
/// the word before the run (BOS if none); `eos` adds the sentence-end
/// transition when the run ends the input.
pub fn convert(kb: &dyn Knowledge, kana: &[char], left_rid: u16, eos: bool, n_best: usize, use_boundary: bool) -> Vec<Candidate> {
    convert_with_cuts(kb, kana, left_rid, eos, n_best, use_boundary, &[])
}

/// Same as `convert`, with bunsetsu boundaries the user forced: each entry of
/// `cuts` is a kana position, and a boundary is forced right before it, so no
/// word may cross it and the word starting there pays the boundary penalties
/// whatever the grammar says.  Positions outside `1..kana.len()` are ignored.
///
/// A cut can only separate; it cannot join what the grammar splits.
pub fn convert_with_cuts(kb: &dyn Knowledge, kana: &[char], left_rid: u16, eos: bool, n_best: usize, use_boundary: bool, cuts: &[usize]) -> Vec<Candidate> {
    convert_ranked(kb, kana, left_rid, eos, n_best, use_boundary, cuts, &History::new())
}

/// Same as `convert_with_cuts`, with every word the user chose before made
/// cheaper by its bias in `hist` (an empty history changes nothing).
#[allow(clippy::too_many_arguments)]
pub fn convert_ranked(kb: &dyn Knowledge, kana: &[char], left_rid: u16, eos: bool, n_best: usize, use_boundary: bool, cuts: &[usize], hist: &History) -> Vec<Candidate> {
    let cuts: Vec<usize> = cuts.iter().copied().filter(|&c| c > 0 && c < kana.len()).collect();
    let (mut out, stuck) = decode_full(kb, kana, left_rid, eos, n_best, use_boundary, LOAN_ENGLISH_COST, &cuts, hist, false);
    if kana.is_empty() {
        return out;
    }
    // Some kana found no word.  Romaji often leaves a long vowel out (bucho,
    // not buchou): try again with a う allowed back in, and keep that reading
    // when it is the cheaper one.  A run that converts as typed never gets here.
    // The same goes for ょ / ゅ with no う after it: a run like べんきょ splits
    // into short words (便器＋ょ) and does not look stuck.
    let open_youon = kana.windows(2).any(|w| matches!(w[0], 'ょ' | 'ゅ') && !matches!(w[1], 'う' | 'ー')) || matches!(kana.last(), Some('ょ' | 'ゅ'));
    if stuck || open_youon {
        let (retried, _) = decode_full(kb, kana, left_rid, eos, n_best, use_boundary, LOAN_ENGLISH_COST, &cuts, hist, true);
        if let (Some(a), Some(b)) = (retried.first(), out.first()) {
            if a.cost < b.cost {
                // what was typed stays within reach, after the corrected readings
                let typed: Vec<Candidate> = out.into_iter().filter(|c| !retried.iter().any(|r| r.surface == c.surface)).collect();
                out = retried;
                out.extend(typed.into_iter().take(2));
            }
        }
    }
    // plain hiragana and katakana are always offered, then the English
    // rendering: the best path when loanword arcs are favoured (こみっとする →
    // commitする), plus the conventional katakana of a whole-run loanword
    let hira: String = kana.iter().collect();
    let kata: String = kana.iter().map(|c| to_katakana(*c)).collect();
    let mut extras = vec![hira.clone(), kata];
    if n_best > 1 {
        for c in decode(kb, kana, left_rid, eos, 2, use_boundary, -2500, &cuts, hist).into_iter().take(2) {
            if c.surface.bytes().any(|b| b.is_ascii_alphabetic()) {
                extras.push(c.surface);
            }
        }
        // a whole-run loanword is one word: it would cross any forced cut
        if kana.len() <= LOAN_MAX_KANA && cuts.is_empty() {
            for w in kb.english_for_kana(&loose_key(&hira)).iter().take(1) {
                if let Some(k) = kb.katakana_for_english(w).first() {
                    extras.push(k.to_string());
                }
            }
        }
    }
    for extra in extras {
        if !out.iter().any(|c| c.surface == extra) {
            // plain kana and loanword spellings are one bunsetsu
            let segs = vec![SegEnd { kana: kana.len(), chars: extra.chars().count() }];
            out.push(Candidate { surface: extra, cost: i64::MAX / 2, segs, reading: None });
        }
    }
    // the whole-sentence N-best spends its slots on the variants of whichever
    // bunsetsu is most ambiguous; these follow it so no bunsetsu's own
    // alternative (全文 → 前文) is out of reach in a long run
    if n_best > 1 {
        if let Some(best) = out.first().cloned() {
            for alt in segment_alternatives(kb, kana, left_rid, eos, use_boundary, &best, hist) {
                if !out.iter().any(|c| c.surface == alt.surface) {
                    out.push(alt);
                }
            }
        }
    }
    out
}

/// Candidates of one bunsetsu on its own reading: its best surfaces, then its
/// plain hiragana and katakana.  `left_rid` is the POS before it.
pub fn segment_choices(kb: &dyn Knowledge, kana: &[char], left_rid: u16, eos: bool, use_boundary: bool, hist: &History) -> Vec<String> {
    let mut out: Vec<String> = decode(kb, kana, left_rid, eos, SEGMENT_CHOICES_N_BEST, use_boundary, LOAN_ENGLISH_COST, &[], hist).into_iter().map(|c| c.surface).collect();
    let hira: String = kana.iter().collect();
    let kata: String = kana.iter().map(|c| to_katakana(*c)).collect();
    for extra in [hira, kata] {
        if !out.contains(&extra) {
            out.push(extra);
        }
    }
    out
}

/// Dearer than any dictionary word's own cost spread, so splitting a text into
/// more words is never cheaper than keeping it as one dictionary word.
const ALIGN_WORD_PRICE: i64 = 20_000;

/// One dictionary word found inside a committed text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlignedWord {
    pub surface: String,
    /// how many kana of the reading it covers
    pub kana_len: usize,
    pub lid: u16,
    pub rid: u16,
}

/// Split a committed `surface` that reads `kana` into the dictionary words it
/// is made of, or None when the dictionary cannot spell it: English, digits,
/// a half-width form, a kanji it lacks.  Learning only wants what it can tell
/// for sure.
///
/// The way with the fewest words wins (then the cheapest): 全文 is one word
/// the user chose, not 全 and 文, even though the converter's own path may
/// split it so (the prefix 全 is nearly free in the dictionary).
pub fn align_words(kb: &dyn Knowledge, kana: &[char], surface: &str) -> Option<Vec<AlignedWord>> {
    type Step = Option<(usize, usize, AlignedWord)>;
    let chars: Vec<char> = surface.chars().collect();
    let n = kana.len();
    // layers[k] maps "chars of the surface used" to the cheapest way to have read k kana that way
    let mut layers: Vec<HashMap<usize, (i64, Step)>> = vec![HashMap::new(); n + 1];
    layers[0].insert(0, (0, None));
    for k in 0..n {
        let reached: Vec<(usize, i64)> = layers[k].iter().map(|(used, (cost, _))| (*used, *cost)).collect();
        if reached.is_empty() {
            continue;
        }
        for (len, e) in kb.prefixes(&kana[k..], kb.max_reading_len()) {
            let word: Vec<char> = e.surface.chars().collect();
            for &(used, cost) in &reached {
                if chars.len() < used + word.len() || chars[used..used + word.len()] != word[..] {
                    continue;
                }
                // every word costs ALIGN_WORD_PRICE on top of its own cost, so
                // fewer, longer words are the cheaper way to spell the text
                let total = cost + e.cost as i64 + ALIGN_WORD_PRICE;
                let step = AlignedWord { surface: e.surface.to_string(), kana_len: len, lid: e.lid, rid: e.rid };
                let slot = layers[k + len].entry(used + word.len()).or_insert((i64::MAX, None));
                if total < slot.0 {
                    *slot = (total, Some((k, used, step)));
                }
            }
        }
    }
    let (mut k, mut used) = (n, chars.len());
    layers[n].get(&used)?;
    let mut words = Vec::new();
    while (k, used) != (0, 0) {
        let (_, step) = layers[k].get(&used)?;
        let (prev_k, prev_used, word) = step.clone()?;
        words.push(word);
        (k, used) = (prev_k, prev_used);
    }
    words.reverse();
    Some(words)
}

/// A bunsetsu the user chose a surface for: its kana range within the run's
/// reading, and the surface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SegmentPick {
    pub kana: (usize, usize),
    pub surface: String,
}

/// `base` with the picked bunsetsu replaced.  A pick whose kana range is not
/// a bunsetsu of `base` (the boundaries moved since) is ignored.
pub fn with_picks(base: &Candidate, picks: &[SegmentPick]) -> Candidate {
    let chars: Vec<char> = base.surface.chars().collect();
    let mut surface = String::new();
    let mut segs: Vec<SegEnd> = Vec::new();
    let (mut kana_start, mut chars_start, mut chars_out) = (0usize, 0usize, 0usize);
    for seg in &base.segs {
        if seg.chars < chars_start || seg.chars > chars.len() {
            return base.clone();
        }
        let original: String = chars[chars_start..seg.chars].iter().collect();
        let text = picks.iter().rev().find(|p| p.kana == (kana_start, seg.kana)).map_or(original, |p| p.surface.clone());
        chars_out += text.chars().count();
        surface.push_str(&text);
        segs.push(SegEnd { kana: seg.kana, chars: chars_out });
        kana_start = seg.kana;
        chars_start = seg.chars;
    }
    Candidate { surface, cost: base.cost, segs, reading: base.reading.clone() }
}

/// Alternatives of the best path's bunsetsu one at a time: each one re-decoded
/// on its own kana span, spliced into the best surface, and ordered by how
/// much dearer it makes the sentence.
fn segment_alternatives(kb: &dyn Knowledge, kana: &[char], left_rid: u16, eos: bool, use_boundary: bool, best: &Candidate, hist: &History) -> Vec<Candidate> {
    let noun = kb.pos().noun_general;
    let chars: Vec<char> = best.surface.chars().collect();
    let mut found: Vec<Candidate> = Vec::new();
    let (mut kana_start, mut chars_start) = (0usize, 0usize);
    for (i, seg) in best.segs.iter().enumerate() {
        if seg.kana <= kana_start || seg.kana > kana.len() || seg.chars < chars_start || seg.chars > chars.len() {
            return found;
        }
        let original: String = chars[chars_start..seg.chars].iter().collect();
        let rid = if i == 0 { left_rid } else { noun };
        let at_end = seg.kana == kana.len();
        let alts = decode(kb, &kana[kana_start..seg.kana], rid, eos && at_end, SEGMENT_ALT_N_BEST, use_boundary, LOAN_ENGLISH_COST, &[], hist);
        // dearer than the segment as it stands, or than the span's own best
        let base = alts.iter().find(|a| a.surface == original).or(alts.first()).map_or(0, |a| a.cost);
        for alt in alts.iter().filter(|a| a.surface != original).take(SEGMENT_ALT_PER_SEG) {
            let alt_chars = alt.surface.chars().count();
            let surface: String = chars[..chars_start].iter().collect::<String>() + &alt.surface + &chars[seg.chars..].iter().collect::<String>();
            let mut segs: Vec<SegEnd> = best.segs[..i].to_vec();
            segs.extend(alt.segs.iter().map(|s| SegEnd { kana: s.kana + kana_start, chars: s.chars + chars_start }));
            segs.extend(best.segs[i + 1..].iter().map(|s| SegEnd { kana: s.kana, chars: s.chars - (seg.chars - chars_start) + alt_chars }));
            found.push(Candidate { surface, cost: best.cost + alt.cost - base, segs, reading: None });
        }
        kana_start = seg.kana;
        chars_start = seg.chars;
    }
    found.sort_by_key(|c| c.cost);
    found.truncate(SEGMENT_ALT_MAX);
    found
}

/// N-best Viterbi over the kana string.  `loan_bias` is added to the cost of
/// loanword arcs (English spelling for a katakana reading).  `cuts` are the
/// validated forced boundary positions (see `convert_with_cuts`).
#[allow(clippy::too_many_arguments)]
fn decode(kb: &dyn Knowledge, kana: &[char], left_rid: u16, eos: bool, n_best: usize, use_boundary: bool, loan_bias: i64, cuts: &[usize], hist: &History) -> Vec<Candidate> {
    decode_full(kb, kana, left_rid, eos, n_best, use_boundary, loan_bias, cuts, hist, false).0
}

/// Extra cost of a word read with one う the user did not type (ぶちょ → 部長).
pub const LONG_VOWEL_COST: i64 = 3000;
/// Longest typed span tried with a う put back.
pub const LONG_VOWEL_MAX_KANA: usize = 6;

/// A kana after which a long vowel is often left out in romaji (bucho, tokyo).
fn takes_long_u(c: char) -> bool {
    matches!(
        c,
        'お' | 'こ' | 'そ' | 'と' | 'の' | 'ほ' | 'も' | 'よ' | 'ろ' | 'ご' | 'ぞ' | 'ど' | 'ぼ' | 'ぽ' | 'ょ'
            | 'う' | 'く' | 'す' | 'つ' | 'ぬ' | 'ふ' | 'む' | 'ゆ' | 'る' | 'ぐ' | 'ず' | 'ぶ' | 'ぷ' | 'ゅ'
    )
}

/// `span` with a う put after one or two of the kana that take one; each with
/// how many were put in.
pub fn long_vowel_readings(span: &[char]) -> Vec<(Vec<char>, i64)> {
    let sites: Vec<usize> = (0..span.len()).filter(|&i| takes_long_u(span[i]) && span.get(i + 1) != Some(&'う')).collect();
    let with = |at: &[usize]| {
        let mut out = Vec::with_capacity(span.len() + at.len());
        for (i, c) in span.iter().enumerate() {
            out.push(*c);
            if at.contains(&i) {
                out.push('う');
            }
        }
        out
    };
    let mut readings = Vec::new();
    for (a, &i) in sites.iter().enumerate() {
        readings.push((with(&[i]), 1));
        for &j in &sites[a + 1..] {
            readings.push((with(&[i, j]), 2));
        }
    }
    readings
}

/// The decoder.  With `long_vowels`, a word may also be read with a う the
/// user left out, at `LONG_VOWEL_COST` each.  The second value tells whether
/// the best path had to pass a kana through unconverted.
#[allow(clippy::too_many_arguments)]
fn decode_full(kb: &dyn Knowledge, kana: &[char], left_rid: u16, eos: bool, n_best: usize, use_boundary: bool, loan_bias: i64, cuts: &[usize], hist: &History, long_vowels: bool) -> (Vec<Candidate>, bool) {
    let n = kana.len();
    if n == 0 {
        return (vec![Candidate { surface: String::new(), cost: 0, segs: Vec::new(), reading: None }], false);
    }
    let k = n_best.max(1);
    let pos_ids = kb.pos();
    // nodes[pos] = hypotheses ending at pos (sorted by cost, ≤ k per distinct rid… we keep k overall)
    let mut nodes: Vec<Vec<Hyp<'_>>> = vec![Vec::new(); n + 1];
    nodes[0].push(Hyp { cost: 0, rid: left_rid, prev_node: 0, prev_rank: 0, surface: None, span: 0, starts_seg: false });
    for pos in 0..n {
        if nodes[pos].is_empty() {
            continue;
        }
        let mut arcs: Vec<(usize, Option<&str>, u16, u16, i64)> = Vec::new(); // (len, surface, lid, rid, cost)
        for (len, e) in kb.prefixes(&kana[pos..], kb.max_reading_len()) {
            // a word the user chose before is cheaper by its bias
            let bias = if hist.is_empty() { 0 } else { hist.bias(&kana[pos..pos + len], e.surface) };
            // and a word whose usual company is in the run, by the cue bonus
            let near = cues::bonus(kana, pos, len, e.surface);
            arcs.push((len, Some(e.surface), e.lid, e.rid, e.cost as i64 - bias as i64 - near));
        }
        // katakana reading of an English word → the English spelling itself
        // (こみっと → commit), as a noun; the kana→kanji N-best then offers it
        for len in 2..=kana.len().saturating_sub(pos).min(LOAN_MAX_KANA) {
            // only where the reading has no native (non-katakana) word: する,
            // した stay Japanese; さーばー, こみっと may become English
            if kb.lookup(&kana[pos..pos + len]).iter().any(|e| !e.kata_only) {
                continue;
            }
            let span: String = kana[pos..pos + len].iter().collect();
            let key = loose_key(&span);
            for (rank, w) in kb.english_for_kana(&key).iter().take(3).enumerate() {
                let ecost = kb.word(w).map(|e| e.cost as i64).unwrap_or(8000);
                arcs.push((len, Some(*w), pos_ids.noun_sahen, pos_ids.noun_sahen, ecost + loan_bias + rank as i64 * 500));
            }
        }
        if long_vowels {
            for len in 2..=(n - pos).min(LONG_VOWEL_MAX_KANA) {
                for (reading, put_in) in long_vowel_readings(&kana[pos..pos + len]) {
                    for e in kb.lookup(&reading).iter().take(4) {
                        arcs.push((len, Some(e.surface), e.lid, e.rid, e.cost as i64 + put_in * LONG_VOWEL_COST));
                    }
                }
            }
        }
        // pass-through single kana (unknown)
        arcs.push((1, None, pos_ids.noun_general, pos_ids.noun_general, UNKNOWN_CHAR_COST));
        let prevs: Vec<(usize, Hyp)> = nodes[pos].iter().copied().enumerate().collect();
        let forced_here = cuts.contains(&pos);
        for (len, surface, lid, rid, wcost) in arcs {
            let end = pos + len;
            // a forced boundary: no word may cross it
            if cuts.iter().any(|&c| pos < c && c < end) {
                continue;
            }
            for &(rank, h) in &prevs {
                let mut total = h.cost + wcost + kb.connection(h.rid, lid) as i64;
                if use_boundary {
                    // sentence start is always a bunsetsu start; after a
                    // non-Japanese token (English, number) only when the
                    // grammar says so (a particle continues the bunsetsu)
                    if pos == 0 {
                        if h.rid == pos_ids.bos || kb.is_boundary(h.rid, lid) {
                            total += kb.prefix_penalty(lid) as i64;
                        }
                    } else if forced_here || kb.is_boundary(h.rid, lid) {
                        total += (kb.suffix_penalty(h.rid) + kb.prefix_penalty(lid)) as i64;
                    }
                }
                // without boundary modelling the whole run is one bunsetsu
                let starts_seg = pos == 0 || (use_boundary && (forced_here || kb.is_boundary(h.rid, lid)));
                let hyp = Hyp { cost: total, rid, prev_node: pos, prev_rank: rank, surface, span: len, starts_seg };
                insert_hyp(&mut nodes[end], hyp, k);
            }
        }
    }
    // final ranking with optional EOS transition
    let mut finals: Vec<(i64, usize)> = nodes[n]
        .iter()
        .enumerate()
        .map(|(r, h)| {
            let mut c = h.cost;
            if eos {
                c += kb.connection(h.rid, pos_ids.bos) as i64;
                if use_boundary {
                    c += kb.suffix_penalty(h.rid) as i64;
                }
            }
            (c, r)
        })
        .collect();
    finals.sort();
    let mut out: Vec<Candidate> = Vec::new();
    let mut best_passed_kana_through = false;
    for (cost, rank) in finals {
        // (surface, kana length, opens a bunsetsu), last word first
        let mut words: Vec<(String, usize, bool)> = Vec::new();
        let mut node = n;
        let mut r = rank;
        while node > 0 {
            let h = nodes[node][r];
            let sf = match h.surface {
                Some(sf) => sf.to_string(),
                None => kana[node - h.span..node].iter().collect(),
            };
            if out.is_empty() && h.surface.is_none() {
                best_passed_kana_through = true;
            }
            words.push((sf, h.span, h.starts_seg));
            node = h.prev_node;
            r = h.prev_rank;
        }
        words.reverse();
        let surface: String = words.iter().map(|w| w.0.as_str()).collect();
        // a bunsetsu ends where the next word opens one, and at the run's end
        let mut segs: Vec<SegEnd> = Vec::new();
        let (mut kana_end, mut chars_end) = (0, 0);
        for (i, (sf, span, _)) in words.iter().enumerate() {
            kana_end += span;
            chars_end += sf.chars().count();
            if words.get(i + 1).is_none_or(|next| next.2) {
                segs.push(SegEnd { kana: kana_end, chars: chars_end });
            }
        }
        // Mozc lists some conjugated forms as katakana words (シマス); when the
        // best candidate already spells that ending in hiragana they only take
        // up a slot
        let spelled_in_best = out.first().is_some_and(|best| polite_katakana_as_hiragana(&surface).iter().any(|h| best.surface.contains(h.as_str())));
        if !out.iter().any(|c| c.surface == surface) && !spelled_in_best {
            out.push(Candidate { surface, cost, segs, reading: None });
        }
        if out.len() >= k {
            break;
        }
    }
    (out, best_passed_kana_through)
}

/// Polite or progressive endings that Mozc also lists in katakana.
const CONJUGATED_ENDINGS: [&str; 4] = ["ます", "ました", "ません", "ている"];

/// The hiragana of each katakana word in `surface` that ends like a conjugated
/// verb (シマス → します).  A real katakana word (アノニマス) stays: the best
/// candidate does not spell its reading out in hiragana.
fn polite_katakana_as_hiragana(surface: &str) -> Vec<String> {
    let is_kata = |c: char| matches!(c, 'ァ'..='ヶ' | 'ー');
    let to_hira = |c: char| if matches!(c, 'ァ'..='ヶ') { char::from_u32(c as u32 - 0x60).unwrap_or(c) } else { c };
    surface
        .split(|c: char| !is_kata(c))
        .filter(|run| !run.is_empty())
        .map(|run| run.chars().map(to_hira).collect::<String>())
        .filter(|hira| CONJUGATED_ENDINGS.iter().any(|e| hira.ends_with(e)))
        .collect()
}

fn insert_hyp<'s>(list: &mut Vec<Hyp<'s>>, h: Hyp<'s>, k: usize) {
    // keep list sorted by cost, at most k entries
    let pos = list.partition_point(|x| x.cost <= h.cost);
    if pos >= k {
        return;
    }
    list.insert(pos, h);
    if list.len() > k {
        list.truncate(k);
    }
}

pub fn to_katakana(c: char) -> char {
    match c {
        'ぁ'..='ゖ' => char::from_u32(c as u32 + 0x60).unwrap_or(c),
        _ => c,
    }
}
