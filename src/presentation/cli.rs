//! Presentation: command-line commands.  Only this layer reads argv and
//! stdin/stdout.

use crate::application::{History, InputSession, Strength};
use crate::domain::{Knowledge, Lang, Piece};
use crate::infrastructure::CorrectionFile;
use std::io::{self, BufRead};
use std::time::Instant;

pub struct Opts {
    pub before: Option<String>,
    pub after: Option<String>,
    pub strength: Strength,
    pub sets: Vec<(String, f64)>,
    pub learn: Option<String>,
    /// weights file to load before / save after (learning)
    pub weights: Option<String>,
    /// update weights while evaluating / replaying
    pub online: bool,
    /// history file of chosen words to load before / save after (with `--online`)
    pub history: Option<String>,
    /// append `before<TAB>typed<TAB>committed` lines here (TUI)
    pub record: Option<String>,
    pub verbose: bool,
    /// `bench --budget`: exit 1 when a resource budget is exceeded
    pub budget: bool,
    pub positional: Vec<String>,
}

pub fn parse_opts(args: &[String]) -> Opts {
    let mut o = Opts { before: None, after: None, strength: Strength::Balanced, sets: Vec::new(), learn: None, weights: None, online: false, history: None, record: None, verbose: false, budget: false, positional: Vec::new() };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--before" => o.before = it.next().cloned(),
            "--after" => o.after = it.next().cloned(),
            "--weights" => o.weights = it.next().cloned(),
            "--online" => o.online = true,
            "--history" => o.history = it.next().cloned(),
            "--record" => o.record = it.next().cloned(),
            "--strength" => {
                o.strength = match it.next().map(|s| s.as_str()) {
                    Some("aggressive") => Strength::Aggressive,
                    Some("conservative") => Strength::Conservative,
                    _ => Strength::Balanced,
                }
            }
            "--set" => {
                if let Some((k, v)) = it.next().and_then(|s| s.split_once('=')) {
                    o.sets.push((k.to_string(), v.parse().expect("number")));
                }
            }
            "--learn" => o.learn = it.next().cloned(),
            "-v" | "--verbose" => o.verbose = true,
            "--budget" => o.budget = true,
            _ => o.positional.push(a.clone()),
        }
    }
    o
}

pub fn session<'k>(kb: &'k dyn Knowledge, o: &Opts) -> InputSession<'k> {
    let mut s = InputSession::new(kb);
    s.set_strength(o.strength);
    if let Some(p) = &o.history {
        if let Ok(t) = std::fs::read_to_string(p) {
            *s.history().lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = History::from_tsv(&t);
        }
    }
    if let Some(p) = &o.weights {
        if let Ok(t) = std::fs::read_to_string(p) {
            s.weights_mut().load_tsv(&t);
        }
    }
    for (k, v) in &o.sets {
        if !s.set(k, *v) {
            eprintln!("unknown param {k}");
        }
    }
    if let Some(b) = &o.before {
        s.set_context_from_text(b);
    }
    if let Some(a) = &o.after {
        s.set_context_after(a);
    }
    if let Some(p) = &o.learn {
        s.load_corrections(&CorrectionFile::new(p));
    }
    s
}

pub const HELP: &str = "kswime — 半角/全角キーのいらないローマ字入力エンジン（依存ゼロ）

  kswime                   対話入力（端末）。Enter 確定、Tab 候補、Ctrl+L 日英切替、Ctrl+U 取消、Ctrl+C 終了
  kswime convert TEXT      一回変換
  kswime judge TEXT        区切り、候補、打鍵ごとの P(英語)
  kswime stream TEXT       1打鍵ずつの推移
  kswime eval FILE.tsv     訂正打鍵数と正解率（カテゴリ<TAB>入力<TAB>期待[<TAB>前文脈]）
  kswime rhythm LOG.tsv    打鍵の間隔で日英を見分けられるかを測る（記録の 5 列目）
  kswime replay LOG.tsv    記録の再生（前文脈<TAB>入力<TAB>確定文。続く #edit 行は確定後の打ち直し）。--online で学習しながら、--history FILE で選んだ語を覚えながら
  kswime predict-eval FILE.tsv  推測変換の採点（打鍵<TAB>狙いの語[<TAB>前文脈]）。hit@1/3/5 と MRR。既定で predict=5
  kswime weights           現在の重み一覧（名前、値、説明）
  kswime bench [FILE.tsv]  資源計測: 起動時間、常駐メモリ、1 打鍵の判定遅延 p50/p99（--budget で上限超過を終了コード 1 に）
  echo TEXT | kswime       行ごとに変換

  --before TEXT  --after TEXT  --strength aggressive|balanced|conservative
  --set key=value  --weights FILE（読込。--online 時と対話入力の終了時に保存）  --online
  --history FILE（変換で選んだ語の履歴。読込。--online の eval / replay では正解の文で確定して学び、終了時に保存。bench にも使える）
  --learn FILE（語ごとの訂正の読込・保存）  --record FILE（対話入力の記録。replay 用）  -v
";

pub fn convert(kb: &dyn Knowledge, o: &Opts) {
    let mut s = session(kb, o);
    s.push_str(&o.positional.join(" "));
    let pieces = s.compose(true);
    println!("{}", s.render(&pieces));
}

pub fn judge(kb: &dyn Knowledge, o: &Opts, load_ms: u128) {
    let mut s = session(kb, o);
    let text = o.positional.join(" ");
    s.push_str(&text);
    let t = Instant::now();
    let a = s.analyze_final();
    let pieces = s.compose_from(&a);
    let dt = t.elapsed();
    println!("{}", s.render(&pieces));
    for p in &pieces {
        let cands = if p.candidates.len() > 1 {
            format!("  [{}]", p.candidates[1..].iter().take(12).cloned().collect::<Vec<_>>().join(" "))
        } else {
            String::new()
        };
        println!("  {:<8} {:<12} {}{}", format!("{:?}", p.lang), p.text, p.kana, cands);
    }
    for line in s.explain(&a) {
        println!("    {line}");
    }
    if o.verbose {
        for (name, f, c) in s.feature_report(&a) {
            println!("    {name:<18} f={f:<10} cost={c:.0}");
        }
    }
    let probs: Vec<String> = text.chars().zip(a.p_en.iter()).map(|(c, p)| format!("{c}:{p:.2}")).collect();
    println!("  P(En) {}", probs.join(" "));
    println!("  stable@0.9={}  cost={}  {:.2} ms (model {load_ms} ms)", a.stable_prefix(0.9), a.best_cost, dt.as_secs_f64() * 1e3);
}

pub fn stream(kb: &dyn Knowledge, o: &Opts) {
    let mut s = session(kb, o);
    for c in o.positional.join(" ").chars() {
        s.push(c);
        // what the IME shows while typing
        let (a, pieces) = s.compose_typing();
        let labels: String = a.p_en.iter().map(|p| if *p > 0.5 { 'E' } else { 'J' }).collect();
        println!("{:<24} {:<24} {} stable={}", s.buffer_string(), s.render(&pieces), labels, a.stable_prefix(0.9));
    }
}

fn normalize(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| match c {
            'ァ'..='ヶ' => char::from_u32(c as u32 - 0x60).unwrap(),
            _ => c.to_ascii_lowercase(),
        })
        .collect()
}

/// Score a TSV case file.  Main metric: correction keystrokes per 1,000
/// typed characters — language flips needed to reach the expected
/// segmentation plus candidate steps needed to reach the expected kanji.
/// Secondary metric: exact-match accuracy (kana or kanji rendering).
/// With `--online` the weights learn from each case after scoring it.
/// Where the wanted word stood among the candidates, one entry per case:
/// `Some(1)` when it was the best candidate itself, `None` when it was not
/// offered at all.
pub struct PredictScores {
    ranks: Vec<Option<usize>>,
}

impl PredictScores {
    pub fn cases(&self) -> usize {
        self.ranks.len()
    }

    /// Cases whose wanted word was within the first `k` candidates.
    pub fn hits_at(&self, k: usize) -> usize {
        self.ranks.iter().filter(|r| r.is_some_and(|r| r <= k)).count()
    }

    pub fn missed(&self) -> usize {
        self.ranks.iter().filter(|r| r.is_none()).count()
    }

    /// Mean of 1/rank over all cases (0 for a miss).
    pub fn reciprocal_rank_mean(&self) -> f64 {
        if self.ranks.is_empty() {
            return 0.0;
        }
        self.ranks.iter().map(|r| r.map_or(0.0, |r| 1.0 / r as f64)).sum::<f64>() / self.ranks.len() as f64
    }
}

/// Score word prediction on `text`: `typed<TAB>wanted word[<TAB>text before]`
/// per line (`#` lines and blank lines are skipped).  Prediction is on unless
/// `--set predict=N` says otherwise.
pub fn predict_scores(kb: &dyn Knowledge, o: &Opts, text: &str) -> PredictScores {
    let mut s = session(kb, o);
    if !o.sets.iter().any(|(k, _)| k == "predict") {
        s.set("predict", DEFAULT_PREDICTIONS);
    }
    let mut ranks = Vec::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() < 2 || line.starts_with('#') {
            continue;
        }
        s.clear();
        s.reset_context();
        if let Some(before) = f.get(2).filter(|b| !b.is_empty()) {
            s.set_context_from_text(before);
        }
        s.push_str(f[0]);
        let pieces = s.compose(true);
        let rank = pieces.iter().rev().find(|p| p.lang == Lang::Ja).and_then(|p| p.candidates.iter().position(|c| c == f[1])).map(|i| i + 1);
        ranks.push(rank);
    }
    PredictScores { ranks }
}

/// Predictions offered when a prediction command is not told how many.
const DEFAULT_PREDICTIONS: f64 = 5.0;

pub fn predict_eval(kb: &dyn Knowledge, o: &Opts) {
    let path = o.positional.first().expect("prediction case file");
    let text = std::fs::read_to_string(path).expect("read");
    let t = Instant::now();
    let r = predict_scores(kb, o, &text);
    let n = r.cases().max(1) as f64;
    println!("cases       {}", r.cases());
    for k in [1, 3, 5] {
        println!("hit@{k:<8} {}/{}  ({:.1}%)", r.hits_at(k), r.cases(), 100.0 * r.hits_at(k) as f64 / n);
    }
    println!("missed      {}", r.missed());
    println!("MRR         {:.3}   ({:.2} ms/case)", r.reciprocal_rank_mean(), t.elapsed().as_secs_f64() * 1000.0 / n);
}

pub fn eval(kb: &dyn Knowledge, o: &Opts) {
    let path = o.positional.first().expect("case file");
    let text = std::fs::read_to_string(path).expect("read");
    let mut by_cat: std::collections::BTreeMap<String, (usize, usize, usize, usize)> = Default::default(); // ok, n, corrections, chars
    let mut fails = Vec::new();
    let t = Instant::now();
    let mut n = 0;
    let mut shared = session(kb, o);
    for line in text.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() < 3 || line.starts_with('#') {
            continue;
        }
        n += 1;
        let (cat, typed, expected) = (f[0], f[1], f[2]);
        shared.clear();
        shared.reset_context();
        if let Some(b) = f.get(3) {
            if !b.is_empty() {
                shared.set_context_from_text(b);
            }
        }
        shared.push_str(typed);
        let a = shared.analyze_final();
        let pieces = shared.compose_from(&a);
        let converted = shared.render(&pieces);
        let kana: String = pieces.iter().map(|p| if p.lang == Lang::Ja { p.kana.as_str() } else { p.text.as_str() }).collect();
        let ok = normalize(&converted) == normalize(expected) || normalize(&kana) == normalize(expected);
        let corr = correction_keystrokes(&shared, &a, &pieces, expected);
        let c = by_cat.entry(cat.to_string()).or_insert((0, 0, 0, 0));
        c.1 += 1;
        c.2 += corr;
        c.3 += typed.chars().count();
        if ok {
            c.0 += 1;
        } else {
            fails.push(format!("[{cat}] {typed:<26} want {expected:<26} got {converted:<26} ({kana}) corr={corr}"));
        }
        if o.online {
            shared.learn_from_expected(expected);
            if o.history.is_some() {
                shared.commit_as(expected);
            }
        }
    }
    let dt = t.elapsed();
    let (mut tp, mut tn, mut tc, mut tch) = (0, 0, 0, 0);
    println!("{:<10} {:>9} {:>8} {:>10}", "category", "exact", "corr", "corr/1000");
    for (cat, (p, q, c, ch)) in &by_cat {
        println!("{cat:<10} {p:>4}/{q:<4} {c:>8} {:>10.1}", 1000.0 * *c as f64 / (*ch).max(1) as f64);
        tp += p;
        tn += q;
        tc += c;
        tch += ch;
    }
    println!(
        "TOTAL      {tp:>4}/{tn:<4} {tc:>8} {:>10.1}   exact {:.1}%  ({:.2} ms/case)",
        1000.0 * tc as f64 / tch.max(1) as f64,
        100.0 * tp as f64 / tn.max(1) as f64,
        dt.as_secs_f64() * 1e3 / n.max(1) as f64
    );
    if o.verbose {
        for f in fails {
            println!("{f}");
        }
    }
    if o.online {
        println!("learning updates: {}", shared.learner().updates);
        if let Some(p) = &o.weights {
            let _ = std::fs::write(p, shared.weights().to_tsv());
        }
        save_history(&shared, o);
    }
}

/// Write what the session learned about chosen words to the `--history` file.
fn save_history(s: &InputSession, o: &Opts) {
    if let Some(p) = &o.history {
        let text = s.history().lock().unwrap_or_else(|poisoned| poisoned.into_inner()).to_tsv();
        let _ = std::fs::write(p, text);
    }
}

/// Keystrokes the user would need to turn the prediction into `expected`:
/// one per maximal keystroke run whose language differs from the gold path
/// (F6/F10 flips) plus candidate steps for Japanese runs whose expected
/// surface is kanji and differs (Tab presses, capped at the candidate count).
/// Returns 0 when the rendering already matches.  When no gold path exists
/// (the expected text cannot be typed with this romaji), counts the whole
/// input as one correction per differing run.
pub fn correction_keystrokes(s: &InputSession, a: &crate::domain::Analysis, pieces: &[Piece], expected: &str) -> usize {
    let n = s.buffer().len();
    let converted = s.render(pieces);
    let kana: String = pieces.iter().map(|p| if p.lang == Lang::Ja { p.kana.as_str() } else { p.text.as_str() }).collect();
    if normalize(&converted) == normalize(expected) {
        return 0;
    }
    let no_bias = std::collections::HashMap::new();
    let lat = crate::application::judge::Lattice::build(s.kb(), s.weights(), s.config(), s.buffer(), s.context(), None, &no_bias, false);
    let Some(gold) = lat.analyze_matching(expected) else {
        // one per stretch of one language, not per word: how finely the
        // lattice cuts a Japanese stretch (なった or なっ|た) is not the
        // user's work
        let mut runs = 0;
        let mut prev: Option<(Lang, usize)> = None;
        for x in a.segments.iter().filter(|x| x.lang != Lang::Neutral) {
            if prev != Some((x.lang, x.start)) {
                runs += 1;
            }
            prev = Some((x.lang, x.end));
        }
        return runs.max(1);
    };
    let label = |an: &crate::domain::Analysis| -> Vec<Lang> {
        let mut v = vec![Lang::Neutral; n];
        for sg in &an.segments {
            for k in sg.start..sg.end {
                v[k] = sg.lang;
            }
        }
        v
    };
    let (lp, lg) = (label(a), label(&gold));
    let mut flips = 0;
    let mut in_run = false;
    for k in 0..n {
        let differs = lp[k] != lg[k] && lg[k] != Lang::Neutral && lp[k] != Lang::Neutral;
        if differs && !in_run {
            flips += 1;
        }
        in_run = differs;
    }
    // candidate steps: only when the languages already agree
    let mut steps = 0;
    if flips == 0 && normalize(&kana) != normalize(expected) {
        let exp_norm = normalize(expected);
        for p in pieces.iter().filter(|p| p.lang == Lang::Ja) {
            // find a candidate contained in expected at the right place: use
            // the first candidate whose normalized form appears in expected
            let pos = p.candidates.iter().position(|c| exp_norm.contains(&normalize(c)));
            steps += match pos {
                Some(i) if i == p.selected => 0,
                Some(i) => i.max(1),
                // a fixed price, not the list's length: otherwise adding
                // candidates would make the score worse for inputs no
                // candidate can fix
                None => UNREACHABLE_CANDIDATE_STEPS,
            };
        }
    }
    flips + steps
}

/// Replay a typing log: `before<TAB>typed<TAB>gold_text` per line.  Reports
/// correction keystrokes per 1,000 characters; with `--online` the weights
/// learn from every line after it is scored (so the number measures what the
/// user would have experienced).
/// One line of a typing log: `before<TAB>typed<TAB>committed`, and from the
/// macOS shell a fourth column, `chosen` when the user changed what was first
/// shown (a candidate, a language, a boundary) or `shown` when the line was
/// accepted as it stood.  A following
/// `#edit<TAB>committed<TAB>observed` line (written by the macOS shell when
/// the user changed the committed text before typing on) replaces the
/// expected text of the record it follows: the user's retyping is a
/// correction the engine never saw, and it is scored like F6/F10 would be.
struct LogRecord<'a> {
    before: &'a str,
    typed: &'a str,
    expected: String,
    edited: bool,
    /// `Some(false)`: accepted as first shown, so the text may hold a mistake
    /// nobody noticed; `None` for a log written before the column existed
    chosen: Option<bool>,
    /// milliseconds between each keystroke and the one before it (the first
    /// is 0); empty when the line was not timed
    gaps: Vec<u32>,
}

fn parse_log(text: &str) -> Vec<LogRecord<'_>> {
    let mut out: Vec<LogRecord> = Vec::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        if f.first() == Some(&"#edit") {
            if let (Some(last), Some(committed), Some(observed)) = (out.last_mut(), f.get(1), f.get(2)) {
                if last.expected == *committed && !observed.is_empty() {
                    last.expected = observed.to_string();
                    last.edited = true;
                }
            }
            continue;
        }
        if f.len() < 3 || line.starts_with('#') {
            continue;
        }
        let chosen = match f.get(3) {
            Some(&"chosen") => Some(true),
            Some(&"shown") => Some(false),
            _ => None,
        };
        // the fifth column: one gap per keystroke, or the line is untimed
        let gaps: Vec<u32> = f.get(4).map(|g| g.split(',').filter_map(|x| x.trim().parse().ok()).collect()).unwrap_or_default();
        let gaps = if gaps.len() == f[1].chars().count() { gaps } else { Vec::new() };
        out.push(LogRecord { before: f[0], typed: f[1], expected: f[2].to_string(), edited: false, chosen, gaps });
    }
    out
}

/// A gap longer than this is a pause to think, not typing rhythm.
const RHYTHM_PAUSE_MS: u32 = 1500;

/// How one stretch of letters was typed: the mean gap before a vowel that
/// follows a consonant (inside a romaji syllable) and the mean of the other
/// gaps (between syllables).  `None` when the stretch has not both kinds.
fn rhythm_of(keys: &[char], gaps: &[u32]) -> Option<(f64, f64)> {
    let vowel = |c: char| matches!(c.to_ascii_lowercase(), 'a' | 'i' | 'u' | 'e' | 'o');
    let (mut inside, mut between): (Vec<f64>, Vec<f64>) = (Vec::new(), Vec::new());
    for i in 1..keys.len() {
        if gaps[i] > RHYTHM_PAUSE_MS {
            continue;
        }
        if vowel(keys[i]) && !vowel(keys[i - 1]) {
            inside.push(gaps[i] as f64);
        } else {
            between.push(gaps[i] as f64);
        }
    }
    if inside.is_empty() || between.is_empty() {
        return None;
    }
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
    Some((mean(&inside), mean(&between)))
}

/// The chance that a value drawn from `a` is larger than one drawn from `b`
/// (ties count half): 0.5 when the two cannot be told apart, 1.0 when every
/// `a` is above every `b`.
fn chance_above(a: &[f64], b: &[f64]) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.5;
    }
    let mut wins = 0.0;
    for x in a {
        for y in b {
            wins += if x > y { 1.0 } else if x == y { 0.5 } else { 0.0 };
        }
    }
    wins / (a.len() * b.len()) as f64
}

fn median(v: &mut [f64]) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    v[v.len() / 2]
}

/// Does the rhythm of typing tell romaji from English?  Romaji is typed
/// consonant-vowel by consonant-vowel: the gap inside a syllable is short and
/// the gap between syllables longer.  An English word has no such beat.  For
/// every timed line the engine now gets right, each word of three letters or
/// more gives the ratio "between / inside"; the report is how well that ratio
/// separates the Japanese words from the English ones, and from the English
/// words that also read as romaji (site, to), where the letters alone do not
/// decide.
pub fn rhythm(kb: &dyn Knowledge, o: &Opts) {
    let path = o.positional.first().expect("log file");
    let text = std::fs::read_to_string(path).expect("read");
    let records = parse_log(&text);
    let mut s = session(kb, o);
    let (mut timed, mut used) = (0usize, 0usize);
    let (mut ja, mut en, mut en_romaji): (Vec<f64>, Vec<f64>, Vec<f64>) = (Vec::new(), Vec::new(), Vec::new());
    let (mut ja_in, mut ja_btw, mut en_in, mut en_btw): (Vec<f64>, Vec<f64>, Vec<f64>, Vec<f64>) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for r in records.iter().filter(|r| !r.gaps.is_empty()) {
        timed += 1;
        s.clear();
        s.reset_context();
        if !r.before.is_empty() {
            s.set_context_from_text(r.before);
        }
        s.push_str(r.typed);
        let a = s.analyze_final();
        let pieces = s.compose_from(&a);
        // only lines whose languages are known: the engine agrees with what
        // was committed, or the user put the line right
        if normalize(&s.render(&pieces)) != normalize(&r.expected) {
            continue;
        }
        used += 1;
        let keys: Vec<char> = r.typed.chars().collect();
        for seg in a.segments.iter().filter(|x| x.lang != Lang::Neutral && x.end - x.start >= 3) {
            let word = &keys[seg.start..seg.end];
            if !word.iter().all(|c| c.is_ascii_alphabetic()) {
                continue;
            }
            let Some((inside, between)) = rhythm_of(word, &r.gaps[seg.start..seg.end]) else { continue };
            let ratio = between / inside.max(1.0);
            if seg.lang == Lang::Ja {
                ja.push(ratio);
                ja_in.push(inside);
                ja_btw.push(between);
            } else {
                en.push(ratio);
                en_in.push(inside);
                en_btw.push(between);
                let raw: String = word.iter().map(|c| c.to_ascii_lowercase()).collect();
                if kb.romaji().convert_all(&raw).iter().any(|k| !k.is_empty() && k.chars().all(|c| !c.is_ascii())) {
                    en_romaji.push(ratio);
                }
            }
        }
    }
    println!("timed lines {timed}, used {used} (the engine's output is the committed text)");
    println!("Japanese words {}: gap inside a syllable {:.0} ms, between syllables {:.0} ms (medians of the word means)", ja.len(), median(&mut ja_in), median(&mut ja_btw));
    println!("English words  {}: gap before a vowel after a consonant {:.0} ms, other gaps {:.0} ms", en.len(), median(&mut en_in), median(&mut en_btw));
    println!("ratio between/inside: Japanese median {:.2}, English median {:.2}", median(&mut ja.clone()), median(&mut en.clone()));
    println!("a Japanese word has the larger ratio than an English word with chance {:.2} (0.50 = rhythm tells nothing)", chance_above(&ja, &en));
    println!("… than an English word that also reads as romaji ({}): {:.2}", en_romaji.len(), chance_above(&ja, &en_romaji));
    if ja.len() < 200 || en.len() < 50 {
        println!("too few words to conclude: wait for at least 200 Japanese and 50 English words");
    }
}

pub fn replay(kb: &dyn Knowledge, o: &Opts) {
    let path = o.positional.first().expect("log file");
    let text = std::fs::read_to_string(path).expect("read");
    let records = parse_log(&text);
    let mut s = session(kb, o);
    let (mut lines, mut corr, mut chars, mut exact, mut edited, mut edited_corr) = (0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
    let mut per_hundred: Vec<(usize, usize)> = Vec::new();
    // why a wrong Japanese word was wrong, by what it would take to put right
    let mut reach = [0usize; 5];
    // lines accepted as first shown then (and not edited after) that come
    // out differently now: one of the two is wrong, and the log cannot say
    // which
    let mut shown_differs = 0usize;
    for r in &records {
        s.clear();
        s.reset_context();
        if !r.before.is_empty() {
            s.set_context_from_text(r.before);
        }
        s.push_str(r.typed);
        let a = s.analyze_final();
        let pieces = s.compose_from(&a);
        let c = correction_keystrokes(&s, &a, &pieces, &r.expected);
        if c == 0 {
            exact += 1;
        } else if r.chosen == Some(false) && !r.edited {
            shown_differs += 1;
            if o.verbose {
                print!("[当時のまま] ");
            }
        } else if !r.edited {
            let why = reach_of(&mut s, &pieces, &r.expected);
            reach[why as usize] += 1;
            if o.verbose {
                print!("{} ", why.tag());
            }
        }
        if r.edited {
            edited += 1;
            edited_corr += c;
            if o.verbose {
                println!("edited  {:<30} {} → {}", r.typed, s.render(&pieces), r.expected);
            }
        } else if o.verbose && c > 0 {
            // what the engine gives now, and what was committed then
            println!("miss {c:>2}  {:<30} {} → {}", r.typed, s.render(&pieces), r.expected);
        }
        lines += 1;
        corr += c;
        chars += r.typed.chars().count();
        if per_hundred.len() < lines / 100 + 1 {
            per_hundred.push((0, 0));
        }
        let last = per_hundred.last_mut().unwrap();
        last.0 += c;
        last.1 += r.typed.chars().count();
        if o.online {
            s.learn_from_expected(&r.expected);
        }
        // with a history file the line is committed as the user had it, so
        // the words chosen are remembered for the lines that follow (without
        // --online nothing else is learned: the weights stay as they are)
        if o.history.is_some() {
            if r.chosen == Some(false) && !r.edited {
                // nobody chose this text: it teaches no choice
                s.commit();
            } else {
                s.commit_as(&r.expected);
            }
        }
    }
    println!("lines {lines}  chars {chars}  corrections {corr}  corr/1000 {:.1}  exact {:.1}%", 1000.0 * corr as f64 / chars.max(1) as f64, 100.0 * exact as f64 / lines.max(1) as f64);
    if edited > 0 {
        println!("post-commit edits {edited} lines ({:.1}% of lines), {edited_corr} of the corrections", 100.0 * edited as f64 / lines.max(1) as f64);
    }
    if shown_differs > 0 {
        println!("accepted as shown then, different now: {shown_differs} lines (counted above; either may be the mistake)");
    }
    if reach.iter().sum::<usize>() > 0 {
        println!(
            "wrong lines by what puts them right: a candidate of the word {}  candidates of its bunsetsu {}  words the dictionary has, not offered {}  not in the dictionary {}  other (language, several words) {}",
            reach[0], reach[1], reach[2], reach[3], reach[4]
        );
    }
    if per_hundred.len() > 1 {
        let trend: Vec<String> = per_hundred.iter().map(|(c, ch)| format!("{:.0}", 1000.0 * *c as f64 / (*ch).max(1) as f64)).collect();
        println!("corr/1000 per 100 lines: {}", trend.join(" "));
    }
    if o.online {
        println!("learning updates: {}", s.learner().updates);
        if let Some(p) = &o.weights {
            let _ = std::fs::write(p, s.weights().to_tsv());
        }
    }
    save_history(&s, o);
}

/// What it would take to put a wrong line right, when one Japanese word of it
/// is wrong and the rest is as expected.
#[derive(Clone, Copy)]
enum Reach {
    /// one of the word's own candidates is the expected text
    Candidate = 0,
    /// choosing other candidates for some of its bunsetsu gives it
    Bunsetsu = 1,
    /// the dictionary can spell it over this reading, but no candidate offers
    /// it: the boundaries differ, or it ranks below what is listed
    NotOffered = 2,
    /// the dictionary cannot spell it over this reading
    NotInDictionary = 3,
    /// a wrong language, or more than one word wrong
    Other = 4,
}

impl Reach {
    fn tag(self) -> &'static str {
        ["[候補]", "[文節]", "[未提示]", "[辞書外]", "[他]"][self as usize]
    }
}

fn reach_of(s: &mut InputSession, pieces: &[Piece], expected: &str) -> Reach {
    // the one piece that differs: the text before and after it is as expected
    let exp: Vec<char> = expected.chars().collect();
    let texts: Vec<Vec<char>> = pieces.iter().map(|p| p.text.chars().collect()).collect();
    let mut found = None;
    for i in 0..pieces.len() {
        let before: Vec<char> = texts[..i].concat();
        let after: Vec<char> = texts[i + 1..].concat();
        if exp.len() >= before.len() + after.len() && exp.starts_with(&before) && exp.ends_with(&after) {
            found = Some((i, exp[before.len()..exp.len() - after.len()].iter().collect::<String>()));
            break;
        }
    }
    let Some((i, want)) = found else { return Reach::Other };
    let p = &pieces[i];
    if p.lang != Lang::Ja || want.is_empty() {
        return Reach::Other;
    }
    if p.candidates.iter().any(|c| *c == want) {
        return Reach::Candidate;
    }
    // each bunsetsu's own candidates, taken in order along the expected text
    if p.segs.len() > 1 {
        let run = pieces[..i].iter().filter(|q| !q.candidates.is_empty()).count();
        let mut lists: Vec<Vec<String>> = Vec::new();
        for k in 0..p.segs.len() {
            s.set_segment_focus(run, k);
            let again = s.compose(true);
            lists.push(again.get(i).map(|q| q.seg_candidates.clone()).unwrap_or_default());
        }
        fn fits(lists: &[Vec<String>], rest: &str) -> bool {
            match lists.split_first() {
                None => rest.is_empty(),
                Some((first, more)) => first.iter().any(|c| !c.is_empty() && rest.starts_with(c.as_str()) && fits(more, &rest[c.len()..])),
            }
        }
        if fits(&lists, &want) {
            return Reach::Bunsetsu;
        }
    }
    let kana: Vec<char> = p.kana.chars().collect();
    match crate::application::convert::align_words(s.kb(), &kana, &want) {
        Some(_) => Reach::NotOffered,
        None => Reach::NotInDictionary,
    }
}

pub fn weights(kb: &dyn Knowledge, o: &Opts) {
    let s = session(kb, o);
    for (i, name) in crate::application::weights::FEATURE_NAMES.iter().enumerate() {
        println!("{name:<18} {:>9.2}  {}", s.weights().w[i], crate::application::weights::FEATURE_DOCS[i]);
    }
}

pub fn line_mode(kb: &dyn Knowledge, o: &Opts) {
    let mut s = session(kb, o);
    for line in io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        s.push_str(&line);
        let pieces = s.commit();
        println!("{}", s.render(&pieces));
    }
}

/// Correction keystrokes charged when none of a run's candidates is the
/// expected text (about a page of the candidate window).
const UNREACHABLE_CANDIDATE_STEPS: usize = 9;

/// Resource budget (第 2 世代計画 9 節).  `kswime bench --budget` fails when
/// any is exceeded so CI can hold the line.
pub const BUDGET_LOAD_MS: u128 = 300;
pub const BUDGET_RSS_MB: f64 = 130.0;
pub const BUDGET_KEY_P99_MS: f64 = 5.0;

/// Resident set size in MB, from the OS (std only: /proc on Linux, `ps` elsewhere).
pub fn resident_mb() -> Option<f64> {
    if let Ok(s) = std::fs::read_to_string("/proc/self/statm") {
        let pages: f64 = s.split_whitespace().nth(1)?.parse().ok()?;
        return Some(pages * 4096.0 / 1_048_576.0);
    }
    let out = std::process::Command::new("ps").args(["-o", "rss=", "-p", &std::process::id().to_string()]).output().ok()?;
    let kb: f64 = String::from_utf8_lossy(&out.stdout).trim().parse().ok()?;
    Some(kb / 1024.0)
}

/// Startup time, resident memory, per-keystroke judge+compose latency.
/// Keystrokes come from FILE.tsv (eval format) or the built-in examples.
pub fn bench(kb: &dyn Knowledge, o: &Opts, load_ms: u128) {
    let rss = resident_mb();
    let mut inputs: Vec<(String, String)> = Vec::new();
    if let Some(path) = o.positional.first() {
        if let Ok(text) = std::fs::read_to_string(path) {
            for line in text.lines() {
                let f: Vec<&str> = line.split('\t').collect();
                if f.len() >= 3 {
                    inputs.push((f.get(3).map(|s| s.to_string()).unwrap_or_default(), f[1].to_string()));
                }
            }
        }
    }
    if inputs.is_empty() {
        for t in ["mitsumoriwoexceldetsukutta", "gitlabnimergeshita", "Please review the pull request today", "kaigihazoomdeyarimasu", "saitekikasaisyoukamotuneniisikisi,cpu,memorinosiyouryou"] {
            inputs.push((String::new(), t.to_string()));
        }
    }
    let mut lat: Vec<f64> = Vec::new();
    let mut keys = 0usize;
    let t_all = Instant::now();
    for (before, typed) in &inputs {
        let mut s = session(kb, o);
        if !before.is_empty() {
            s.set_context_from_text(before);
        }
        for c in typed.chars() {
            let t = Instant::now();
            s.push(c);
            let _ = s.compose_typing(); // what the IME runs per keystroke
            lat.push(t.elapsed().as_secs_f64() * 1000.0);
            keys += 1;
        }
        let _ = s.commit();
    }
    lat.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let pct = |p: f64| lat.get(((lat.len() as f64 - 1.0) * p) as usize).copied().unwrap_or(0.0);
    let (p50, p99, max) = (pct(0.5), pct(0.99), lat.last().copied().unwrap_or(0.0));
    let rss_after = resident_mb();
    println!("load        {load_ms} ms            (budget {BUDGET_LOAD_MS})");
    if let Some(r) = rss {
        println!("rss         {r:.0} MB            (budget {BUDGET_RSS_MB:.0}; after bench {:.0})", rss_after.unwrap_or(r));
    }
    println!("keystrokes  {keys} in {} lines, {:.0} ms total", inputs.len(), t_all.elapsed().as_secs_f64() * 1000.0);
    println!("per key     p50 {p50:.2} ms  p99 {p99:.2} ms  max {max:.2} ms   (budget p99 {BUDGET_KEY_P99_MS})");
    let over = load_ms > BUDGET_LOAD_MS || rss.is_some_and(|r| r > BUDGET_RSS_MB) || p99 > BUDGET_KEY_P99_MS;
    println!("{}", if over { "OVER BUDGET" } else { "within budget" });
    if over && o.budget {
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::parse_log;

    #[test]
    fn an_edit_line_replaces_the_expected_text_of_the_record_before_it() {
        let log = "\tkore\tこれ\n#edit\tこれ\tコレ\n\tsore\tそれ\n#edit\tちがう\tx\n\tare\tあれ\n#edit\tあれ\t\n";
        let r = parse_log(log);
        assert_eq!(r.len(), 3);
        assert_eq!((r[0].expected.as_str(), r[0].edited), ("コレ", true));
        // an edit that does not name the previous commit is ignored
        assert_eq!((r[1].expected.as_str(), r[1].edited), ("それ", false));
        // a deletion (empty observed text) is not a correction target
        assert_eq!((r[2].expected.as_str(), r[2].edited), ("あれ", false));
    }

    #[test]
    fn the_fourth_column_says_whether_the_user_changed_the_line() {
        let r = parse_log("\tisi\t石\tchosen\n\tkore\tこれ\tshown\n\tare\tあれ\n");
        assert_eq!(r.iter().map(|x| x.chosen).collect::<Vec<_>>(), vec![Some(true), Some(false), None]);
        assert_eq!(r[0].expected, "石");
    }
    #[test]
    fn the_fifth_column_holds_one_gap_per_keystroke() {
        let r = parse_log("\tisi\t石\tchosen\t0,110,190\n\tkore\tこれ\tshown\t0,100\n\tare\tあれ\tshown\t\n");
        assert_eq!(r[0].gaps, vec![0, 110, 190]);
        assert!(r[1].gaps.is_empty(), "gaps that do not cover the keystrokes are dropped");
        assert!(r[2].gaps.is_empty());
    }

    #[test]
    fn rhythm_separates_the_gap_inside_a_syllable_from_the_others() {
        // k-a-m-i: a and i follow a consonant
        let keys: Vec<char> = "kami".chars().collect();
        assert_eq!(super::rhythm_of(&keys, &[0, 100, 200, 120]), Some((110.0, 200.0)));
        // a pause is not rhythm
        assert_eq!(super::rhythm_of(&keys, &[0, 100, 5000, 120]), None);
        assert_eq!(super::chance_above(&[2.0, 3.0], &[1.0]), 1.0);
        assert_eq!(super::chance_above(&[1.0], &[1.0]), 0.5);
    }
}
