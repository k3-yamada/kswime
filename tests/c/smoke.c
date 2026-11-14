#include "../../include/kswime.h"
#include <stdio.h>
#include <string.h>
int main(void) {
    KswEngine *e = ksw_new();
    ksw_set_context(e, "I bought a ");
    ksw_push(e, "kite");
    ksw_compose(e, 1);
    printf("%s\n", ksw_rendered(e));
    ksw_clear(e); ksw_reset_context(e);
    ksw_push(e, "kaigihazoomdeyarimasu");
    int n = ksw_compose(e, 1);
    printf("%s pieces=%d\n", ksw_rendered(e), n);
    for (int i = 0; i < n; i++)
        printf("  lang=%d %s kana=%s cands=%d\n", ksw_piece_lang(e, i), ksw_piece_text(e, i), ksw_piece_kana(e, i), ksw_piece_candidate_count(e, i));
    ksw_next_candidate(e, -1, 1); ksw_compose(e, 1);
    printf("%s\n", ksw_rendered(e));
    printf("commit: %s  buffer_len=%d\n", ksw_commit(e), ksw_buffer_len(e));
    ksw_push(e, "repo"); ksw_compose(e, 1); printf("%s -> ", ksw_rendered(e));
    ksw_toggle_last_language(e); ksw_compose(e, 1); printf("%s\n", ksw_rendered(e));
    printf("corrections: %s", ksw_export_corrections(e));

    /* the newer calls: each must do what its header comment says */
    int failed = 0;
#define CHECK(cond, what) do { if (!(cond)) { printf("FAIL: %s\n", what); failed = 1; } } while (0)

    /* user dictionary: a word the dictionary lacks, then taken away */
    ksw_clear(e); ksw_reset_context(e);
    ksw_set_user_dictionary(e, "つまの\t妻野\t固有名詞\n");
    ksw_push(e, "tsumanosan"); ksw_compose(e, 1);
    CHECK(strstr(ksw_rendered(e), "妻野") != NULL, "user dictionary word is converted");
    /* taking learning back: nothing was learned in this composition yet */
    ksw_undo_learning(e);
    CHECK(ksw_undo_learning(e) == 0, "after undoing learning there is nothing left to undo");
    /* registering on the spot: the reading of a piece, and a line added once */
    CHECK(strcmp(ksw_piece_segment_kana(e, 0, 99), ksw_piece_kana(e, 0)) == 0, "a bunsetsu out of range reads as the whole piece");
    CHECK(strcmp(ksw_user_dictionary_add(e, "", "つまの", "妻野"), "つまの\t妻野\n") == 0, "a word is added as one line");
    CHECK(strcmp(ksw_user_dictionary_add(e, "つまの\t妻野\n", "ツマノ", "妻野"), "つまの\t妻野\n") == 0, "the same word is not added twice");
    CHECK(ksw_user_dictionary_add(e, "", "tsumano", "妻野")[0] == 0, "a reading that is not kana is refused");
    ksw_set_user_dictionary(e, "");
    ksw_clear(e); ksw_push(e, "tsumanosan"); ksw_compose(e, 1);
    CHECK(strstr(ksw_rendered(e), "妻野") == NULL, "user dictionary can be taken away");

    /* the candidates of one bunsetsu */
    ksw_clear(e); ksw_push(e, "kikannnokouseikakuninnisyouhouwozenbunnnisitekaisyaku");
    int pieces = ksw_compose(e, 1);
    int segs = pieces > 0 ? ksw_piece_segment_count(e, 0) : 0;
    CHECK(segs > 1, "a long run has several bunsetsu");
    ksw_set_segment_focus(e, 0, segs - 2);
    ksw_compose(e, 1);
    CHECK(ksw_piece_seg_candidate_count(e, 0) > 1, "the focused bunsetsu has its own candidates");
    char before[256];
    strncpy(before, ksw_rendered(e), sizeof before - 1); before[sizeof before - 1] = 0;
    CHECK(ksw_next_segment_candidate(e, 0, segs - 2, 1) != 0, "the focused bunsetsu can be stepped");
    ksw_compose(e, 1);
    CHECK(strcmp(before, ksw_rendered(e)) != 0, "stepping changes the text");
    CHECK(ksw_select_segment_candidate(e, 0, segs - 2, ksw_piece_seg_selected(e, 0)) != 0, "a bunsetsu candidate can be selected");

    /* the history of chosen words: shared, saved, loaded, erased */
    ksw_clear(e);
    KswEngine *e2 = ksw_new();
    ksw_import_history(e, "# kswime history v1\n#tick\t1\nw\tかいぎ\t懐疑\t3878\t1\t1\n");
    ksw_push(e2, "kaigi"); ksw_compose(e2, 1);
    CHECK(strcmp(ksw_rendered(e2), "懐疑") == 0, "a second engine sees the shared history");
    CHECK(strstr(ksw_export_history(e2), "懐疑") != NULL, "the history can be exported");
    ksw_reset_learning(e);
    ksw_clear(e2); ksw_push(e2, "kaigi"); ksw_compose(e2, 1);
    CHECK(strcmp(ksw_rendered(e2), "懐疑") == 0, "resetting one engine's learning keeps the shared history");
    ksw_clear_history(e);
    ksw_clear(e2); ksw_push(e2, "kaigi"); ksw_compose(e2, 1);
    CHECK(strcmp(ksw_rendered(e2), "会議") == 0, "clearing the history forgets it for every engine");
    ksw_free(e2);

    printf(failed ? "smoke: FAILED\n" : "smoke: ok\n");
    ksw_free(e);
    return failed;
}
