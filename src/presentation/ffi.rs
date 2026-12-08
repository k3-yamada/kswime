//! Presentation: C ABI for native front-ends (the macOS Input Method Kit
//! shell in `macos/`).  See `include/kswime.h`.
//!
//! Conventions: all strings are UTF-8; strings returned by the engine stay
//! valid until the next call on the same engine; `lang` is 0 = Japanese,
//! 1 = English, 2 = neutral; `run` indexes Japanese runs (negative counts
//! from the end).  One model is loaded per process and shared.

use crate::application::history::new_shared;
use crate::application::{Form, History, InputSession, SharedHistory, Strength};
use crate::domain::{Knowledge, Lang, Piece};
use crate::infrastructure::{correction_file, load_embedded_model, user_dictionary, Model, WithUserWords};
use std::ffi::{c_char, c_int, CStr, CString};
use std::sync::{Mutex, OnceLock};

static MODEL: OnceLock<Model<'static>> = OnceLock::new();

fn model() -> &'static Model<'static> {
    MODEL.get_or_init(load_embedded_model)
}

/// The history of chosen words, one for the whole process: what is learned
/// in one input field applies in the next.
static HISTORY: OnceLock<SharedHistory> = OnceLock::new();

fn shared_history() -> SharedHistory {
    HISTORY.get_or_init(new_shared).clone()
}

pub struct KswEngine {
    session: InputSession<'static>,
    pieces: Vec<Piece>,
    p_en: Vec<f64>,
    strings: Vec<CString>,
    rendered: CString,
}

impl KswEngine {
    fn keep(&mut self, s: String) -> *const c_char {
        let c = CString::new(s.replace('\0', "")).unwrap();
        let p = c.as_ptr();
        self.strings.push(c);
        p
    }
}

fn lang_code(l: Lang) -> c_int {
    match l {
        Lang::Ja => 0,
        Lang::En => 1,
        Lang::Neutral => 2,
    }
}

unsafe fn cstr<'a>(p: *const c_char) -> &'a str {
    if p.is_null() {
        return "";
    }
    unsafe { CStr::from_ptr(p) }.to_str().unwrap_or("")
}

/// Load the embedded model (first call) and create an engine.
#[unsafe(no_mangle)]
pub extern "C" fn ksw_new() -> *mut KswEngine {
    let mut session = InputSession::new(model());
    session.set_history(shared_history());
    let e = KswEngine {
        session,
        pieces: Vec::new(),
        p_en: Vec::new(),
        strings: Vec::new(),
        rendered: CString::default(),
    };
    Box::into_raw(Box::new(e))
}

/// # Safety
/// `e` must come from `ksw_new` and not be used afterwards.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_free(e: *mut KswEngine) {
    if !e.is_null() {
        drop(unsafe { Box::from_raw(e) });
    }
}

/// Pre-load the model (call once at start-up to hide the ~0.3 s).
#[unsafe(no_mangle)]
pub extern "C" fn ksw_preload() {
    let _ = model();
}

/// 0 = aggressive, 1 = balanced, 2 = conservative.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_set_strength(e: *mut KswEngine, s: c_int) {
    let e = unsafe { &mut *e };
    e.session.set_strength(match s {
        0 => Strength::Aggressive,
        2 => Strength::Conservative,
        _ => Strength::Balanced,
    });
}

/// Set any feature weight or config value by name.  Returns 1 if known.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_set_param(e: *mut KswEngine, key: *const c_char, value: f64) -> c_int {
    let e = unsafe { &mut *e };
    e.session.set(unsafe { cstr(key) }, value) as c_int
}

/// Text before the caret (from the host's surrounding-text API).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_set_context(e: *mut KswEngine, before: *const c_char) {
    let e = unsafe { &mut *e };
    e.session.set_context_from_text(unsafe { cstr(before) });
}

/// Text right after the caret.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_set_context_after(e: *mut KswEngine, after: *const c_char) {
    let e = unsafe { &mut *e };
    e.session.set_context_after(unsafe { cstr(after) });
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_reset_context(e: *mut KswEngine) {
    unsafe { &mut *e }.session.reset_context();
}

/// Append keystrokes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_push(e: *mut KswEngine, text: *const c_char) {
    let e = unsafe { &mut *e };
    e.session.push_str(unsafe { cstr(text) });
}

/// Remove the last keystroke.  Returns 0 when the buffer was empty.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_backspace(e: *mut KswEngine) -> c_int {
    unsafe { &mut *e }.session.backspace().is_some() as c_int
}

/// 1 when the user changed what was first shown for this composition (chose
/// a candidate, forced a language, moved a boundary); call before `ksw_commit`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_user_changed(e: *mut KswEngine) -> c_int {
    unsafe { &*e }.session.user_changed() as c_int
}

/// Replace keystrokes `[start, end)` with `text` (typing or deleting at a
/// caret inside the composition).  Returns 0 when the range is not inside
/// the buffer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_splice(e: *mut KswEngine, start: c_int, end: c_int, text: *const c_char) -> c_int {
    let e = unsafe { &mut *e };
    if start < 0 || end < 0 {
        return 0;
    }
    e.session.splice(start as usize, end as usize, unsafe { cstr(text) }) as c_int
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_clear(e: *mut KswEngine) {
    unsafe { &mut *e }.session.clear();
}

/// Number of keystrokes in the buffer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_buffer_len(e: *mut KswEngine) -> c_int {
    unsafe { &*e }.session.buffer().len() as c_int
}

/// The raw buffer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_buffer(e: *mut KswEngine) -> *const c_char {
    let e = unsafe { &mut *e };
    let s = e.session.buffer_string();
    e.keep(s)
}

/// Judge and convert.  `final_input` != 0 decides every keystroke; 0 lets a
/// short tail stay undecided while typing.  Returns the number of pieces.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_compose(e: *mut KswEngine, final_input: c_int) -> c_int {
    let e = unsafe { &mut *e };
    // while typing, the pieces are the ones Enter would commit (see compose_typing)
    let (a, pieces) = if final_input != 0 {
        let a = e.session.analyze_final();
        let p = e.session.compose_from(&a);
        (a, p)
    } else {
        e.session.compose_typing()
    };
    e.pieces = pieces;
    e.p_en = a.p_en;
    e.strings.clear();
    e.rendered = CString::new(e.session.render(&e.pieces)).unwrap();
    e.pieces.len() as c_int
}

/// Whole composed line of the last `ksw_compose`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_rendered(e: *mut KswEngine) -> *const c_char {
    unsafe { &*e }.rendered.as_ptr()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_piece_lang(e: *mut KswEngine, i: c_int) -> c_int {
    unsafe { &*e }.pieces.get(i as usize).map(|p| lang_code(p.lang)).unwrap_or(-1)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_piece_start(e: *mut KswEngine, i: c_int) -> c_int {
    unsafe { &*e }.pieces.get(i as usize).map(|p| p.start as c_int).unwrap_or(-1)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_piece_end(e: *mut KswEngine, i: c_int) -> c_int {
    unsafe { &*e }.pieces.get(i as usize).map(|p| p.end as c_int).unwrap_or(-1)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_piece_pending(e: *mut KswEngine, i: c_int) -> c_int {
    unsafe { &*e }.pieces.get(i as usize).map(|p| p.pending as c_int).unwrap_or(0)
}

/// 0 = confident, 1 = tentative, 2 = undecided.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_piece_confidence(e: *mut KswEngine, i: c_int) -> c_int {
    unsafe { &*e }.pieces.get(i as usize).map(|p| p.confidence as c_int).unwrap_or(0)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_piece_text(e: *mut KswEngine, i: c_int) -> *const c_char {
    let e = unsafe { &mut *e };
    let s = e.pieces.get(i as usize).map(|p| p.text.clone()).unwrap_or_default();
    e.keep(s)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_piece_kana(e: *mut KswEngine, i: c_int) -> *const c_char {
    let e = unsafe { &mut *e };
    let s = e.pieces.get(i as usize).map(|p| p.kana.clone()).unwrap_or_default();
    e.keep(s)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_piece_candidate_count(e: *mut KswEngine, i: c_int) -> c_int {
    unsafe { &*e }.pieces.get(i as usize).map(|p| p.candidates.len() as c_int).unwrap_or(0)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_piece_selected(e: *mut KswEngine, i: c_int) -> c_int {
    unsafe { &*e }.pieces.get(i as usize).map(|p| p.selected as c_int).unwrap_or(0)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_piece_candidate(e: *mut KswEngine, i: c_int, c: c_int) -> *const c_char {
    let e = unsafe { &mut *e };
    let s = e.pieces.get(i as usize).and_then(|p| p.candidates.get(c as usize)).cloned().unwrap_or_default();
    e.keep(s)
}

/// Number of bunsetsu in the selected candidate of Japanese piece `i` (0 for
/// other pieces).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_piece_segment_count(e: *mut KswEngine, i: c_int) -> c_int {
    unsafe { &*e }.pieces.get(i as usize).map(|p| p.segs.len() as c_int).unwrap_or(0)
}

/// Keystroke position where bunsetsu `j` of piece `i` ends (the last one ends
/// the piece), or -1.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_piece_segment_key_end(e: *mut KswEngine, i: c_int, j: c_int) -> c_int {
    unsafe { &*e }.pieces.get(i as usize).and_then(|p| p.segs.get(j as usize)).map(|s| s.key_end as c_int).unwrap_or(-1)
}

/// Where bunsetsu `j` of piece `i` ends in the piece's text, in UTF-16 code
/// units (what `NSRange` counts), or -1.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_piece_segment_utf16_end(e: *mut KswEngine, i: c_int, j: c_int) -> c_int {
    let e = unsafe { &*e };
    let Some(p) = e.pieces.get(i as usize) else { return -1 };
    let Some(s) = p.segs.get(j as usize) else { return -1 };
    p.text.chars().take(s.chars).map(char::len_utf16).sum::<usize>() as c_int
}

/// The reading (hiragana) of bunsetsu `j` of Japanese piece `i`; of the whole
/// piece when it has no bunsetsu or `j` is out of range.  "" for other pieces.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_piece_segment_kana(e: *mut KswEngine, i: c_int, j: c_int) -> *const c_char {
    let e = unsafe { &mut *e };
    let kana = e.pieces.get(i as usize).filter(|p| p.lang == Lang::Ja).map(|p| {
        let part = usize::try_from(j).ok().and_then(|j| {
            let end = p.segs.get(j)?.key_end;
            let start = if j == 0 { p.start } else { p.segs[j - 1].key_end };
            e.session.kana_of_keys(start, end)
        });
        part.unwrap_or_else(|| p.kana.clone())
    });
    e.keep(kana.unwrap_or_default())
}

/// Move the bunsetsu boundary at keystroke `pos` of a Japanese run by one
/// kana (`forward` = 1: later, 0: earlier) and return its new keystroke
/// position, or -1 when there is no kana left to step to.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_step_cut(e: *mut KswEngine, pos: c_int, forward: c_int) -> c_int {
    let e = unsafe { &mut *e };
    if pos < 0 {
        return -1;
    }
    e.session.step_cut(pos as usize, forward != 0).map(|p| p as c_int).unwrap_or(-1)
}

/// P(English) of keystroke `i` from the last `ksw_compose`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_p_en(e: *mut KswEngine, i: c_int) -> f64 {
    unsafe { &*e }.p_en.get(i as usize).copied().unwrap_or(0.0)
}

/// Keystrokes from the start that are decided with ≥ `confidence`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_stable_prefix(e: *mut KswEngine, confidence: f64) -> c_int {
    unsafe { &*e }.p_en.iter().take_while(|p| **p >= confidence || **p <= 1.0 - confidence).count() as c_int
}

/// Cycle the candidate of the `run`-th Japanese run by `step`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_next_candidate(e: *mut KswEngine, run: c_int, step: c_int) -> c_int {
    unsafe { &mut *e }.session.next_candidate(run as isize, step as isize) as c_int
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_select_candidate(e: *mut KswEngine, run: c_int, index: c_int) -> c_int {
    unsafe { &mut *e }.session.select_candidate(run as isize, index as usize) as c_int
}

/// Tell the engine which bunsetsu of the `run`-th piece with candidates has
/// the focus: after the next `ksw_compose`, `ksw_piece_seg_*` describe that
/// bunsetsu's own candidates.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_set_segment_focus(e: *mut KswEngine, run: c_int, seg: c_int) {
    unsafe { &mut *e }.session.set_segment_focus(run.max(0) as usize, seg.max(0) as usize);
}

/// Step bunsetsu `seg` of run `run` through its candidates (wrapping round),
/// leaving the rest of the run alone.  Returns 0 when it has none.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_next_segment_candidate(e: *mut KswEngine, run: c_int, seg: c_int, step: c_int) -> c_int {
    unsafe { &mut *e }.session.next_segment_candidate(run.max(0) as usize, seg.max(0) as usize, step as isize) as c_int
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_select_segment_candidate(e: *mut KswEngine, run: c_int, seg: c_int, index: c_int) -> c_int {
    unsafe { &mut *e }.session.select_segment_candidate(run.max(0) as usize, seg.max(0) as usize, index.max(0) as usize) as c_int
}

/// Candidates of the focused bunsetsu of piece `i` (0 unless the piece has
/// several bunsetsu and one has the focus).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_piece_seg_candidate_count(e: *mut KswEngine, i: c_int) -> c_int {
    unsafe { &*e }.pieces.get(i as usize).map(|p| p.seg_candidates.len() as c_int).unwrap_or(0)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_piece_seg_candidate(e: *mut KswEngine, i: c_int, c: c_int) -> *const c_char {
    let e = unsafe { &mut *e };
    let s = e.pieces.get(i as usize).and_then(|p| p.seg_candidates.get(c as usize)).cloned().unwrap_or_default();
    e.keep(s)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_piece_seg_selected(e: *mut KswEngine, i: c_int) -> c_int {
    unsafe { &*e }.pieces.get(i as usize).map(|p| p.seg_selected as c_int).unwrap_or(0)
}

/// Select a width form of the `run`-th piece with candidates: 0 = half-width
/// katakana (F8), 1 = full-width alphanumerics (F9).  Returns 0 when the
/// piece is not a Japanese run or `form` is unknown.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_select_form(e: *mut KswEngine, run: c_int, form: c_int) -> c_int {
    let form = match form {
        0 => Form::HalfKatakana,
        1 => Form::FullRoman,
        _ => return 0,
    };
    unsafe { &mut *e }.session.select_form(run as isize, form) as c_int
}

/// Flip the language of the last token and learn it.  Returns the new
/// language code or -1 when the buffer is empty.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_toggle_last_language(e: *mut KswEngine) -> c_int {
    match unsafe { &mut *e }.session.toggle_last_language() {
        Some((_, l)) => lang_code(l),
        None => -1,
    }
}

/// Force keystrokes [start, end) to Japanese (0) or English (1) for this
/// composition and learn from it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_force_language(e: *mut KswEngine, start: c_int, end: c_int, lang: c_int) {
    let e = unsafe { &mut *e };
    let n = e.session.buffer().len() as c_int;
    if start < 0 || end > n || start >= end {
        return;
    }
    let l = if lang == 1 { Lang::En } else { Lang::Ja };
    e.session.force_language(start as usize, end as usize, l);
}

/// Move a language boundary for this composition WITHOUT learning (one
/// keystroke per Shift+arrow press).  The adjustment is learned once, when
/// the composition is committed or typing continues; backspace and clear
/// discard it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_nudge_language(e: *mut KswEngine, start: c_int, end: c_int, lang: c_int) {
    let e = unsafe { &mut *e };
    let n = e.session.buffer().len() as c_int;
    if start < 0 || end > n || start >= end {
        return;
    }
    let l = if lang == 1 { Lang::En } else { Lang::Ja };
    e.session.nudge_language(start as usize, end as usize, l);
}

/// Force (`on` = 1) or remove (`on` = 0) a bunsetsu boundary before keystroke
/// `pos` inside a Japanese run.  Returns 1 when `pos` is inside the buffer,
/// else 0.  A cut that is not on a kana boundary of a Japanese run is kept
/// but has no effect.  Committing or clearing forgets all cuts.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_set_cut(e: *mut KswEngine, pos: c_int, on: c_int) -> c_int {
    let e = unsafe { &mut *e };
    if pos < 0 {
        return 0;
    }
    e.session.set_cut(pos as usize, on != 0) as c_int
}

/// One explanation line per decided token of the last `ksw_compose`,
/// joined with newlines.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_explain(e: *mut KswEngine) -> *const c_char {
    let e = unsafe { &mut *e };
    let a = e.session.analyze_final();
    let s = e.session.explain(&a).join("\n");
    e.keep(s)
}

/// Learned feature weights as `name<TAB>value` lines (the host persists them).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_export_weights(e: *mut KswEngine) -> *const c_char {
    let e = unsafe { &mut *e };
    let s = e.session.weights().to_tsv();
    e.keep(s)
}

/// Secret mode: 1 pauses all learning (token memory and weights stay as
/// they are; corrections still apply to the current composition).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_set_learning_paused(e: *mut KswEngine, paused: c_int) {
    let e = unsafe { &mut *e };
    e.session.learning_paused = paused != 0;
}

/// Forget learned weights and token memory (back to the shipped defaults).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_reset_learning(e: *mut KswEngine) {
    let e = unsafe { &mut *e };
    *e.session.weights_mut() = Default::default();
    e.session.load_corrections(&correction_file::MemoryStore(std::cell::RefCell::new(Vec::new())));
    e.session.clear_corrections();
    // An adjustment begun before the erase must not repopulate the profile.
    e.session.discard_pending_learning();
    // The history of chosen words is shared by every engine and is not touched
    // here: each controller calls this when it notices an erase, and the
    // second one must not wipe what the first one's input has taught since.
    // `ksw_clear_history` erases it, once.
}

/// Forget the history of chosen words, which every engine of the process
/// shares.  Call it once per erase (not once per engine).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_clear_history(e: *mut KswEngine) {
    unsafe { &*e }.session.history().lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clear();
}

/// The history of chosen words as text (`w` / `b` lines; the front-end saves it).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_export_history(e: *mut KswEngine) -> *const c_char {
    let e = unsafe { &mut *e };
    let text = e.session.history().lock().unwrap_or_else(|poisoned| poisoned.into_inner()).to_tsv();
    e.keep(text)
}

/// Replace the history every engine of the process shares with `text`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_import_history(e: *mut KswEngine, text: *const c_char) {
    let e = unsafe { &mut *e };
    *e.session.history().lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = History::from_tsv(unsafe { cstr(text) });
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_import_weights(e: *mut KswEngine, text: *const c_char) {
    let e = unsafe { &mut *e };
    e.session.weights_mut().load_tsv(unsafe { cstr(text) });
}

/// Teach the engine that `token` is Japanese (0) or English (1).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_feedback(e: *mut KswEngine, token: *const c_char, lang: c_int) {
    let e = unsafe { &mut *e };
    let l = if lang == 1 { Lang::En } else { Lang::Ja };
    e.session.feedback(unsafe { cstr(token) }, l);
}

/// Commit: returns the composed text, clears the buffer, keeps context.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_commit(e: *mut KswEngine) -> *const c_char {
    let e = unsafe { &mut *e };
    let pieces = e.session.commit();
    let text = e.session.render(&pieces);
    e.pieces.clear();
    e.p_en.clear();
    e.strings.clear();
    e.rendered = CString::new(text.replace('\0', "")).unwrap();
    e.rendered.as_ptr()
}

/// The user dictionary every engine of the process shares: rebuilt (and its
/// words leaked, see `WithUserWords::new`) only when the text changes.
static USER_WORDS: Mutex<Option<(String, &'static WithUserWords<'static>)>> = Mutex::new(None);

fn user_knowledge(text: &str) -> &'static dyn Knowledge {
    let words = user_dictionary::parse(text);
    if words.is_empty() {
        return model();
    }
    let mut cache = USER_WORDS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((cached, kb)) = cache.as_ref() {
        if cached == text {
            return *kb;
        }
    }
    let kb: &'static WithUserWords<'static> = Box::leak(Box::new(WithUserWords::new(model(), &words)));
    *cache = Some((text.to_string(), kb));
    kb
}

/// Give the engine the user's own words (`reading<TAB>surface` lines; an
/// empty text takes them away).  What was typed so far is kept.
///
/// # Safety
/// `e` must come from `ksw_new`; `text` a NUL-terminated string or null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_set_user_dictionary(e: *mut KswEngine, text: *const c_char) {
    let e = unsafe { &mut *e };
    e.session.set_knowledge(user_knowledge(unsafe { cstr(text) }));
}

/// The user dictionary text `text` with the word `reading<TAB>surface` added
/// (unchanged when it is already there), for the host to save and hand back
/// to `ksw_set_user_dictionary`.  "" when the pair cannot be a dictionary
/// line (empty side, reading not kana, tab or line break in the surface).
///
/// # Safety
/// `e` must come from `ksw_new`; the strings NUL-terminated or null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_user_dictionary_add(
    e: *mut KswEngine,
    text: *const c_char,
    reading: *const c_char,
    surface: *const c_char,
) -> *const c_char {
    let e = unsafe { &mut *e };
    let added = unsafe { user_dictionary::add(cstr(text), cstr(reading), cstr(surface)) };
    e.keep(added.unwrap_or_default())
}

/// Take back what was learned since the current composition began (see
/// `InputSession::undo_learning`): for Esc on a composition, and for a
/// Backspace or an undo right after a commit.  1 when something was taken back.
///
/// # Safety
/// `e` must come from `ksw_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_undo_learning(e: *mut KswEngine) -> c_int {
    unsafe { &mut *e }.session.undo_learning() as c_int
}

/// Learned corrections as `token<TAB>bias` lines (the host persists them).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_export_corrections(e: *mut KswEngine) -> *const c_char {
    let e = unsafe { &mut *e };
    let s = correction_file::format(&e.session.corrections());
    e.keep(s)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_import_corrections(e: *mut KswEngine, text: *const c_char) {
    let e = unsafe { &mut *e };
    let store = correction_file::MemoryStore(std::cell::RefCell::new(correction_file::parse(unsafe { cstr(text) })));
    e.session.load_corrections(&store);
}

/// `text` with its LaTeX written as Unicode symbols (`\alpha` as α, `x^2` as
/// x²), or an empty string when nothing in it is LaTeX.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksw_latex_unicode(e: *mut KswEngine, text: *const c_char) -> *const c_char {
    let e = unsafe { &mut *e };
    let out = crate::domain::latex::to_unicode(unsafe { cstr(text) }).unwrap_or_default();
    e.keep(out)
}

/// Library version string.
#[unsafe(no_mangle)]
pub extern "C" fn ksw_version() -> *const c_char {
    static V: &[u8] = concat!(env!("CARGO_PKG_VERSION"), "\0").as_bytes();
    V.as_ptr() as *const c_char
}
