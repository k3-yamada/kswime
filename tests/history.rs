//! The learned choices of converted words: counts, biases, the cap, and the
//! plain-text file they live in.

use kswime::application::history::{History, HistoryCaps};

fn chars(s: &str) -> Vec<char> {
    s.chars().collect()
}

#[test]
fn an_empty_history_knows_nothing() {
    let h = History::new();
    assert!(h.is_empty());
    assert_eq!(h.bias(&chars("かいぎ"), "懐疑"), 0);
}

#[test]
fn choosing_a_word_over_the_default_gives_it_a_bias_that_grows_with_the_cost_gap() {
    let mut h = History::new();
    // 懐疑 cost 7016 against the default 会議 3638: a gap of 3378, plus the margin
    h.choose(&chars("かいぎ"), "懐疑", 3378);
    assert_eq!(h.bias(&chars("かいぎ"), "懐疑"), 3878);
    // a small gap still gets the floor
    h.choose(&chars("きのう"), "昨日", 10);
    assert_eq!(h.bias(&chars("きのう"), "昨日"), 2500);
    // and the bias never passes the ceiling
    h.choose(&chars("あ"), "亜", 30_000);
    assert_eq!(h.bias(&chars("あ"), "亜"), 7500);
    // the reading is part of the key: the same surface under another reading is untouched
    assert_eq!(h.bias(&chars("かいき"), "懐疑"), 0);
}

#[test]
fn a_word_passed_over_loses_part_of_its_bias() {
    let mut h = History::new();
    h.choose(&chars("かいぎ"), "懐疑", 3378);
    h.pass_over(&chars("かいぎ"), "懐疑");
    assert_eq!(h.bias(&chars("かいぎ"), "懐疑"), 3878 - 2500);
    h.pass_over(&chars("かいぎ"), "懐疑");
    assert_eq!(h.bias(&chars("かいぎ"), "懐疑"), 0);
    // passing over a word never learned changes nothing
    h.pass_over(&chars("あ"), "亜");
    assert_eq!(h.bias(&chars("あ"), "亜"), 0);
}

#[test]
fn counting_a_commit_does_not_move_the_bias() {
    let mut h = History::new();
    h.count(&chars("かいぎ"), "会議", None);
    h.count(&chars("かいぎ"), "会議", Some("定例"));
    assert_eq!(h.bias(&chars("かいぎ"), "会議"), 0);
    assert_eq!(h.uses(&chars("かいぎ"), "会議"), 2);
    assert_eq!(h.uses_after("定例", &chars("かいぎ"), "会議"), 1);
    assert_eq!(h.uses_after("別の", &chars("かいぎ"), "会議"), 0);
}

#[test]
fn the_oldest_entries_are_forgotten_beyond_the_cap() {
    let mut h = History::with_caps(HistoryCaps { words: 3, bigrams: 3 });
    for (i, w) in ["一", "二", "三", "四"].iter().enumerate() {
        h.choose(&chars("よみ"), w, 1000 + i as i32);
    }
    assert_eq!(h.bias(&chars("よみ"), "一"), 0, "the oldest goes first");
    for w in ["二", "三", "四"] {
        assert!(h.bias(&chars("よみ"), w) > 0, "{w}");
    }
    assert_eq!(h.word_count(), 3);
}

#[test]
fn using_a_word_again_keeps_it_from_being_forgotten() {
    let mut h = History::with_caps(HistoryCaps { words: 2, bigrams: 2 });
    h.choose(&chars("よみ"), "一", 1000);
    h.choose(&chars("よみ"), "二", 1000);
    h.count(&chars("よみ"), "一", None); // 一 is newer than 二 now
    h.choose(&chars("よみ"), "三", 1000);
    assert!(h.bias(&chars("よみ"), "一") > 0);
    assert_eq!(h.bias(&chars("よみ"), "二"), 0);
}

#[test]
fn the_history_round_trips_through_its_text_file() {
    let mut h = History::new();
    h.choose(&chars("かいぎ"), "懐疑", 3378);
    h.count(&chars("かいぎ"), "懐疑", Some("定例"));
    h.count(&chars("かいぎ"), "会議", None);
    let text = h.to_tsv();
    assert!(text.starts_with("# kswime history v1"), "{text}");
    let back = History::from_tsv(&text);
    assert_eq!(back.bias(&chars("かいぎ"), "懐疑"), 3878);
    assert_eq!(back.uses(&chars("かいぎ"), "懐疑"), 1);
    assert_eq!(back.uses_after("定例", &chars("かいぎ"), "懐疑"), 1);
    assert_eq!(back.uses(&chars("かいぎ"), "会議"), 1);
    // and writing it again changes nothing
    assert_eq!(back.to_tsv(), text);
}

#[test]
fn a_damaged_line_costs_only_itself() {
    let text = "# kswime history v1\n#tick\t9\nw\tかいぎ\t懐疑\t3878\t4\t7\nw\tこわれた\nw\tえ\t絵\tnot-a-number\t1\t1\n\nb\t定例\tかいぎ\t会議\t2\t8\nゴミ\n";
    let h = History::from_tsv(text);
    assert_eq!(h.bias(&chars("かいぎ"), "懐疑"), 3878);
    assert_eq!(h.uses_after("定例", &chars("かいぎ"), "会議"), 2);
    assert_eq!(h.word_count(), 1);
}

#[test]
fn a_word_used_often_and_after_the_word_before_scores_higher() {
    let mut h = History::new();
    h.count(&chars("かいぎろく"), "会議録", Some("定例"));
    h.count(&chars("かいぎろく"), "会議録", Some("定例"));
    h.count(&chars("かいぎしつ"), "会議室", None);
    let after = |prev: Option<&str>, reading: &str, surface: &str| h.score(&chars(reading), surface, prev);
    assert!(after(None, "かいぎろく", "会議録") > after(None, "かいぎしつ", "会議室"), "used twice beats once");
    assert!(after(Some("定例"), "かいぎろく", "会議録") > after(None, "かいぎろく", "会議録"), "after the word before it scores more");
    assert_eq!(after(Some("定例"), "かいぎしつ", "会議室"), after(None, "かいぎしつ", "会議室"));
    assert_eq!(after(None, "あ", "亜"), 0);
    // the points have a ceiling, so a word used a hundred times does not drown the dictionary
    let mut busy = History::new();
    for _ in 0..100 {
        busy.count(&chars("かいぎろく"), "会議録", Some("定例"));
    }
    assert!(busy.score(&chars("かいぎろく"), "会議録", Some("定例")) <= 12_000);
}

#[test]
fn learned_words_are_found_by_the_start_of_their_reading() {
    let mut h = History::new();
    h.count(&chars("かいぎろく"), "会議録", None);
    h.count(&chars("かいぎ"), "会議", None);
    h.count(&chars("きのう"), "昨日", None);
    let found = h.completions(&chars("かいぎ"));
    // only the longer reading continues the prefix
    assert_eq!(found, vec![("かいぎろく".to_string(), "会議録".to_string())]);
    assert!(h.completions(&chars("あ")).is_empty());
}

#[test]
fn clearing_forgets_everything() {
    let mut h = History::new();
    h.choose(&chars("かいぎ"), "懐疑", 3378);
    h.clear();
    assert!(h.is_empty());
    assert_eq!(h.bias(&chars("かいぎ"), "懐疑"), 0);
}
