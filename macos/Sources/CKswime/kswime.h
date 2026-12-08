/* kswime — C ABI of the dependency-free Japanese/English input engine.
 *
 * All strings are UTF-8 and NUL-terminated.  Strings returned by the engine
 * are owned by the engine and stay valid until the next call on the same
 * engine.  lang: 0 = Japanese, 1 = English, 2 = neutral.  run: index of a
 * Japanese run inside the composition; negative counts from the end.
 * One model is loaded per process (first ksw_new / ksw_preload, ~0.3 s).
 * The engine is not thread-safe; call it from one thread.
 */
#ifndef KSWIME_H
#define KSWIME_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct KswEngine KswEngine;

const char *ksw_version(void);
void        ksw_preload(void);

KswEngine  *ksw_new(void);
void        ksw_free(KswEngine *e);

/* configuration: 0 aggressive, 1 balanced, 2 conservative */
void        ksw_set_strength(KswEngine *e, int32_t strength);
int32_t     ksw_set_param(KswEngine *e, const char *key, double value);

/* context from the host's surrounding text */
void        ksw_set_context(KswEngine *e, const char *before_caret);
void        ksw_set_context_after(KswEngine *e, const char *after_caret);
void        ksw_reset_context(KswEngine *e);

/* keystroke buffer */
void        ksw_push(KswEngine *e, const char *utf8);
int32_t     ksw_backspace(KswEngine *e);   /* 0 when the buffer was empty */
/* utf8 with its LaTeX written as Unicode symbols (\alpha as α, x^2 as x²);
 * "" when nothing in it is LaTeX.  Valid until the next call on e. */
const char *ksw_latex_unicode(KswEngine *e, const char *utf8);
/* 1 when the user changed what was first shown for this composition (chose a
 * candidate, forced a language, moved a boundary); call before ksw_commit */
int32_t     ksw_user_changed(KswEngine *e);
/* replace keystrokes [start, end) with text: typing or deleting at a caret
 * inside the composition.  0 when the range is not inside the buffer */
int32_t     ksw_splice(KswEngine *e, int32_t start, int32_t end, const char *text);
void        ksw_clear(KswEngine *e);
int32_t     ksw_buffer_len(KswEngine *e);
const char *ksw_buffer(KswEngine *e);

/* composition: judge + convert.  final_input=0 while typing, 1 on commit-like
 * keys.  Returns the number of pieces; query them with ksw_piece_*. */
int32_t     ksw_compose(KswEngine *e, int32_t final_input);
const char *ksw_rendered(KswEngine *e);
int32_t     ksw_piece_lang(KswEngine *e, int32_t i);
int32_t     ksw_piece_start(KswEngine *e, int32_t i);
int32_t     ksw_piece_end(KswEngine *e, int32_t i);
int32_t     ksw_piece_pending(KswEngine *e, int32_t i);
int32_t     ksw_piece_confidence(KswEngine *e, int32_t i); /* 0 sure, 1 tentative, 2 undecided */
const char *ksw_piece_text(KswEngine *e, int32_t i);
const char *ksw_piece_kana(KswEngine *e, int32_t i);
int32_t     ksw_piece_candidate_count(KswEngine *e, int32_t i);
int32_t     ksw_piece_selected(KswEngine *e, int32_t i);
const char *ksw_piece_candidate(KswEngine *e, int32_t i, int32_t c);
double      ksw_p_en(KswEngine *e, int32_t keystroke);
int32_t     ksw_stable_prefix(KswEngine *e, double confidence);

/* candidates */
int32_t     ksw_next_candidate(KswEngine *e, int32_t run, int32_t step);
int32_t     ksw_select_candidate(KswEngine *e, int32_t run, int32_t index);
/* Candidates of one bunsetsu: set the focus, compose, then read the piece's
 * ksw_piece_seg_* (empty unless the run has several bunsetsu). */
void        ksw_set_segment_focus(KswEngine *e, int32_t run, int32_t seg);
int32_t     ksw_next_segment_candidate(KswEngine *e, int32_t run, int32_t seg, int32_t step);
int32_t     ksw_select_segment_candidate(KswEngine *e, int32_t run, int32_t seg, int32_t index);
int32_t     ksw_piece_seg_candidate_count(KswEngine *e, int32_t i);
const char *ksw_piece_seg_candidate(KswEngine *e, int32_t i, int32_t c);
int32_t     ksw_piece_seg_selected(KswEngine *e, int32_t i);
/* width form of a Japanese run: form 0 = half-width katakana (F8),
 * 1 = full-width alphanumerics (F9).  0 when the piece is not Japanese. */
int32_t     ksw_select_form(KswEngine *e, int32_t run, int32_t form);

/* learning.  Forcing a language is the user's correction: the per-token
 * memory and the feature weights both move (perceptron step).  The host
 * persists both exports between sessions. */
int32_t     ksw_toggle_last_language(KswEngine *e);  /* new lang, -1 if empty */
void        ksw_force_language(KswEngine *e, int32_t start, int32_t end, int32_t lang);
/* Same, but without learning: for moving a boundary one keystroke at a time.
 * The adjustment is learned once, on ksw_commit or the next ksw_push;
 * ksw_backspace and ksw_clear discard it. */
void        ksw_nudge_language(KswEngine *e, int32_t start, int32_t end, int32_t lang);
/* Force (on=1) or remove (on=0) a bunsetsu boundary before keystroke `pos`
 * inside a Japanese run.  Returns 1 when pos is inside the buffer, else 0.
 * A cut that is not on a kana boundary of a Japanese run is kept but has no
 * effect.  ksw_commit and ksw_clear forget all cuts. */
int32_t     ksw_set_cut(KswEngine *e, int32_t pos, int32_t on);
/* Move the bunsetsu boundary at keystroke `pos` of a Japanese run by one kana
 * (forward=1: later, 0: earlier); returns its new keystroke position, or -1
 * when there is no kana left to step to. */
int32_t     ksw_step_cut(KswEngine *e, int32_t pos, int32_t forward);

/* bunsetsu of the selected candidate of Japanese piece i (0 for other pieces).
 * The last one ends the piece.  utf16_end counts UTF-16 code units of the
 * piece's text, as NSRange does. */
int32_t     ksw_piece_segment_count(KswEngine *e, int32_t i);
int32_t     ksw_piece_segment_key_end(KswEngine *e, int32_t i, int32_t j);    /* -1 if none */
int32_t     ksw_piece_segment_utf16_end(KswEngine *e, int32_t i, int32_t j);  /* -1 if none */
/* hiragana reading of bunsetsu j of Japanese piece i (of the whole piece when
 * it has no bunsetsu); "" for other pieces */
const char *ksw_piece_segment_kana(KswEngine *e, int32_t i, int32_t j);
void        ksw_feedback(KswEngine *e, const char *token, int32_t lang);
const char *ksw_export_corrections(KswEngine *e);    /* "token\tbias\n"... */
void        ksw_import_corrections(KswEngine *e, const char *text);
const char *ksw_export_weights(KswEngine *e);        /* "NAME\tvalue\n"... */
void        ksw_import_weights(KswEngine *e, const char *text);
/* The history of chosen words, one for the whole process (shared by every
 * engine): "w\t..." / "b\t..." lines the front-end saves and loads.
 * ksw_reset_learning leaves it alone (every engine calls that when it notices
 * an erase); ksw_clear_history forgets it, once per erase. */
const char *ksw_export_history(KswEngine *e);
void        ksw_import_history(KswEngine *e, const char *text);
void        ksw_clear_history(KswEngine *e);
/* The user's own words, "reading\tsurface\n"...; "" takes them away. */
void        ksw_set_user_dictionary(KswEngine *e, const char *text);
/* `text` with "reading\tsurface" added as a line (unchanged when already
 * there); "" when the pair cannot be a dictionary line.  The host saves the
 * result and hands it to ksw_set_user_dictionary. */
const char *ksw_user_dictionary_add(KswEngine *e, const char *text, const char *reading, const char *surface);
void        ksw_set_learning_paused(KswEngine *e, int32_t paused); /* secret mode */
void        ksw_reset_learning(KswEngine *e);        /* defaults; forgets tokens too */
/* Take back what was learned since the current composition began (corrected
 * languages, the weights they moved, the words a commit counted).  Call it
 * when the user gives a composition up (Esc) or deletes what was just
 * committed; it works until the next composition begins.  1 = taken back. */
int32_t     ksw_undo_learning(KswEngine *e);
const char *ksw_explain(KswEngine *e);               /* one line per token, "\n"-joined */

/* commit: returns the composed text, clears the buffer, keeps context */
const char *ksw_commit(KswEngine *e);

#ifdef __cplusplus
}
#endif
#endif
