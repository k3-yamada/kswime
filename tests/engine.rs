use kswime::application::convert::{convert as convert_plain, convert_with_cuts};
use kswime::domain::PosGrammar;
use kswime::domain::JapaneseLexicon;
use kswime::infrastructure::user_dictionary::{self, UserPos, WithUserWords};
use kswime::{InputSession as Engine, Lang, Learner, Model, Weights};
use std::sync::OnceLock;

fn model() -> &'static Model<'static> {
    static M: OnceLock<Model<'static>> = OnceLock::new();
    M.get_or_init(kswime::load_embedded_model)
}

fn convert(text: &str) -> String {
    let mut e = Engine::new(model());
    e.push_str(text);
    let p = e.compose(true);
    e.render(&p)
}

fn kana(text: &str) -> String {
    let mut e = Engine::new(model());
    e.push_str(text);
    e.compose(true).iter().map(|p| if p.lang == Lang::Ja { p.kana.clone() } else { p.text.clone() }).collect()
}

fn convert_before(before: &str, text: &str) -> String {
    let mut e = Engine::new(model());
    e.set_context_from_text(before);
    e.push_str(text);
    let p = e.compose(true);
    e.render(&p)
}

// ---- baseline behaviour with the rolled-back (unlearned) weights ----------

#[test]
fn headline_examples() {
    assert_eq!(convert("mitsumoriwoexceldetsukutta"), "見積もりをexcelで作った");
    assert_eq!(convert("gitlabnimergeshita"), "gitlabにmergeした");
    assert_eq!(convert("cursordecommitsuru"), "cursorでcommitする");
    assert_eq!(convert("Please review it"), "Please review it");
    assert_eq!(convert("kaigihazoomdeyarimasu"), "会議はzoomでやります");
    assert_eq!(kana("kyouhaiitenkidesune"), "きょうはいいてんきですね");
    assert_eq!(kana("kitekudasai"), "きてください");
}

#[test]
fn context_decides_ambiguous_words() {
    assert_eq!(convert_before("Please ", "make"), "make");
    assert_eq!(convert_before("I want ", "to see"), "to see");
    // a lone "to" after English is a coin flip for the unlearned model
    // (P(En) ≈ 0.5); it is one of the cases learning is for
    assert_eq!(convert_before("これ", "to"), "と");
    assert_eq!(convert_before("it is the ", "same"), "same");
}

#[test]
fn saved_weights_hold_only_what_differs_from_the_defaults() {
    // a file listing every weight pins the defaults of the build that wrote
    // it, so a later change of a default never reached an installed IME
    let mut w = Weights::default();
    assert_eq!(w.to_tsv(), "", "untouched weights save nothing");
    w.set("EN_BIAS", -600.0);
    assert_eq!(w.to_tsv(), "EN_BIAS\t-600\n");
    let mut back = Weights::default();
    back.load_tsv(&w.to_tsv());
    assert_eq!(back, w, "a learned value survives the round trip");
}

#[test]
fn short_english_word_glued_after_japanese_stays_japanese() {
    // "an" is an English word, but glued to a Japanese noun it is almost
    // always あん (案); reading it as English left 案 out of the candidates
    assert_eq!(convert("me-rubunmenan"), "メール文面あん");
    assert_eq!(convert("shiryouan"), "資料あん");
    // real English next to Japanese is untouched
    assert_eq!(convert("kaigi on"), "会議 on");
    assert_eq!(convert("kaigiMTG"), "会議MTG");
    assert_eq!(convert("pushsita"), "pushした");
}

#[test]
fn sentences_typed_without_a_space_after_the_period_are_not_one_domain() {
    // "a.b" with letters on both sides is a domain, but a long word after the
    // dot is the next sentence, not a top-level domain or an extension
    assert_eq!(
        convert("syoutisimasita.sessyonnsyuuryousimasu."),
        "承知しました。セッション終了します。"
    );
    // real domains and file names stay verbatim
    assert_eq!(convert("www.example.com"), "www.example.com");
    assert_eq!(convert("docs.rs"), "docs.rs");
    assert_eq!(convert("config.toml"), "config.toml");
}

#[test]
fn identifiers_are_their_own_source() {
    // structural, not a learned weight: tokens with identifier punctuation
    assert_eq!(convert("taro@example.com"), "taro@example.com");
    assert_eq!(convert("https://example.com/path"), "https://example.com/path");
    assert_eq!(convert("i18n"), "i18n");
    assert_eq!(convert("k8s"), "k8s");
    assert_eq!(convert("10ji"), "10時");
}

#[test]
fn punctuation_follows_language() {
    assert_eq!(convert("kore,sore."), "これ、それ。");
    assert_eq!(convert("yes!"), "yes!");
    assert_eq!(convert("hai!"), "はい！");
    assert_eq!(convert("OKdesu"), "OKです");
    // punctuation follows the sentence: an English noun inside a Japanese
    // sentence is still followed by 、 (from the user's typing log)
    assert_eq!(convert("cpu,memorinosiyouryou"), "cpu、メモリの使用量");
    assert_eq!(convert_before("意識し、", "cpu,memori"), "cpu、メモリ");
    assert_eq!(convert("Please review it, thanks."), "Please review it, thanks.");
    // decimal points and digit groups are not sentence punctuation
    assert_eq!(convert("10.5kiro"), "10.5キロ");
}

#[test]
fn loanword_bridge_both_directions() {
    // katakana reading typed in romaji → the English spelling is a candidate
    let mut e = Engine::new(model());
    e.push_str("komitto");
    let p = e.compose(true);
    assert_eq!(p[0].text, "コミット");
    assert!(p[0].candidates.contains(&"commit".to_string()));
    // and inside a sentence, with the rest converted around it
    let mut e = Engine::new(model());
    e.push_str("komittosuru");
    assert!(e.compose(true)[0].candidates.contains(&"commitする".to_string()));
    // a reading without any Japanese word converts to the English word
    assert_eq!(convert("guuguru"), "google");
    // English word → its katakana forms as candidates
    let mut e = Engine::new(model());
    e.push_str("server");
    let p = e.compose(true);
    assert_eq!(p[0].candidates[0], "server");
    assert!(p[0].candidates.contains(&"サーバー".to_string()));
    assert!(e.next_candidate(-1, 1));
    assert_eq!(e.compose(true)[0].text, "サーバー");
}

#[test]
fn width_forms_of_katakana_and_ascii() {
    use kswime::domain::transliterate::{to_fullwidth_ascii, to_halfwidth_katakana};
    assert_eq!(to_halfwidth_katakana("メール"), "ﾒｰﾙ");
    // voiced and semi-voiced marks become their own half-width characters
    assert_eq!(to_halfwidth_katakana("ガッコウ"), "ｶﾞｯｺｳ");
    assert_eq!(to_halfwidth_katakana("パン"), "ﾊﾟﾝ");
    assert_eq!(to_halfwidth_katakana("ヴィ"), "ｳﾞｨ");
    // anything that is not katakana stays as it is
    assert_eq!(to_halfwidth_katakana("漢字ab"), "漢字ab");
    assert_eq!(to_fullwidth_ascii("me-ru 1"), "ｍｅ－ｒｕ　１");
}

#[test]
fn f8_f9_forms_are_candidates_and_can_be_selected() {
    use kswime::Form;
    let mut e = Engine::new(model());
    e.push_str("me-ru");
    let ja = e.compose(true).into_iter().find(|p| p.lang == Lang::Ja).unwrap();
    assert!(ja.candidates.contains(&"ﾒｰﾙ".to_string()));
    assert!(ja.candidates.contains(&"ｍｅ－ｒｕ".to_string()));
    // a form the run cannot take is refused, and selecting one sticks
    assert!(e.select_form(-1, Form::HalfKatakana));
    assert_eq!(e.compose(true).iter().find(|p| p.lang == Lang::Ja).unwrap().text, "ﾒｰﾙ");
    assert!(e.select_form(-1, Form::FullRoman));
    assert_eq!(e.compose(true).iter().find(|p| p.lang == Lang::Ja).unwrap().text, "ｍｅ－ｒｕ");
    // the extra forms are the last candidates: the converter's own come first
    assert_eq!(e.compose(true).iter().find(|p| p.lang == Lang::Ja).unwrap().candidates[0], "メール");
}

#[test]
fn candidates_and_cycling() {
    let mut e = Engine::new(model());
    e.push_str("kanji");
    let p = e.compose(true);
    let ja = p.iter().find(|p| p.lang == Lang::Ja).unwrap();
    assert!(ja.candidates.len() > 2);
    assert!(ja.candidates.contains(&"漢字".to_string()));
    assert!(ja.candidates.contains(&"かんじ".to_string()));
    assert!(ja.candidates.contains(&"カンジ".to_string()));
    let first = ja.text.clone();
    assert!(e.next_candidate(-1, 1));
    assert_ne!(e.compose(true).iter().find(|p| p.lang == Lang::Ja).unwrap().text, first);
}

#[test]
fn long_run_offers_each_bunsetsus_alternatives() {
    // 8 whole-sentence N-best slots fill up with the variants of 機関／商法
    // and never reach 前文; every bunsetsu's own alternative must be reachable
    let mut e = Engine::new(model());
    e.push_str("kikannnokouseikakuninnisyouhouwozenbunnnisitekaisyaku");
    let p = e.compose(true);
    let ja = p.iter().find(|p| p.lang == Lang::Ja).unwrap();
    assert_eq!(ja.text, "機関の構成確認に商法を全文にして解釈");
    assert!(ja.candidates.contains(&"機関の構成確認に商法を前文にして解釈".to_string()), "{:?}", ja.candidates);
    // the converter's own order and the plain-kana forms keep their places
    assert_eq!(ja.candidates[0], ja.text);
    let kana_at = ja.candidates.iter().position(|c| c == &ja.kana).unwrap();
    assert!(kana_at <= 9, "plain kana moved to {kana_at}");
}

// ---- candidates of the focused bunsetsu ---------------------------------------

const LONG_RUN: &str = "kikannnokouseikakuninnisyouhouwozenbunnnisitekaisyaku";

fn first_ja(e: &Engine) -> kswime::Piece {
    e.compose(true).into_iter().find(|p| p.lang == Lang::Ja).unwrap()
}

/// The bunsetsu of the first Japanese run whose current surface is `word`.
fn segment_showing(e: &mut Engine, word: &str) -> usize {
    let n = first_ja(e).segs.len();
    (0..n)
        .find(|&k| {
            e.set_segment_focus(0, k);
            let p = first_ja(e);
            p.seg_candidates.get(p.seg_selected).is_some_and(|s| s == word)
        })
        .unwrap_or_else(|| {
            let shown: Vec<String> = (0..n)
                .map(|k| {
                    e.set_segment_focus(0, k);
                    let p = first_ja(e);
                    p.seg_candidates.get(p.seg_selected).cloned().unwrap_or_default()
                })
                .collect();
            panic!("no bunsetsu shows {word}: {shown:?}")
        })
}

#[test]
fn focused_bunsetsu_offers_its_own_alternatives() {
    let mut e = Engine::new(model());
    e.push_str(LONG_RUN);
    let k = segment_showing(&mut e, "全文にして");
    let p = first_ja(&e);
    assert!(p.seg_candidates.contains(&"前文にして".to_string()), "{:?}", p.seg_candidates);
    // only that bunsetsu's words, not whole-sentence variants
    assert!(p.seg_candidates.iter().all(|c| c.chars().count() <= 8), "{:?}", p.seg_candidates);
    let at = p.seg_candidates.iter().position(|c| c == "前文にして").unwrap();
    assert!(e.select_segment_candidate(0, k, at));
    let after = first_ja(&e);
    assert_eq!(after.text, "機関の構成確認に商法を前文にして解釈");
    assert_eq!(after.segs.len(), p.segs.len());
    assert_eq!(after.seg_candidates[after.seg_selected], "前文にして");
}

#[test]
fn cycling_the_focused_bunsetsu_leaves_the_rest_alone() {
    let mut e = Engine::new(model());
    e.push_str(LONG_RUN);
    let k = segment_showing(&mut e, "全文にして");
    let before = first_ja(&e).text;
    assert!(e.next_segment_candidate(0, k, 1));
    let after = first_ja(&e).text;
    assert_ne!(after, before);
    assert!(after.starts_with("機関の構成確認に商法を") && after.ends_with("解釈"), "{after}");
    // back round to where it began
    let n = first_ja(&e).seg_candidates.len() as isize;
    assert!(e.next_segment_candidate(0, k, n - 1));
    assert_eq!(first_ja(&e).text, before);
}

#[test]
fn choosing_a_whole_candidate_drops_the_bunsetsu_picks() {
    let mut e = Engine::new(model());
    e.push_str(LONG_RUN);
    let k = segment_showing(&mut e, "全文にして");
    assert!(e.next_segment_candidate(0, k, 1));
    assert!(e.next_candidate(0, 1));
    let p = first_ja(&e);
    assert_eq!(p.text, p.candidates[1]);
}

#[test]
fn the_focused_bunsetsu_does_not_outlive_the_composition() {
    let mut e = Engine::new(model());
    e.push_str(LONG_RUN);
    let k = segment_showing(&mut e, "全文にして");
    assert!(!first_ja(&e).seg_candidates.is_empty());
    e.commit();
    // the next composition starts with no bunsetsu in focus, so nothing is worked out for one
    e.push_str(LONG_RUN);
    assert!(first_ja(&e).seg_candidates.is_empty(), "stale focus on bunsetsu {k}");
}

#[test]
fn a_run_of_one_bunsetsu_keeps_to_whole_candidates() {
    let mut e = Engine::new(model());
    e.push_str("kanji");
    e.set_segment_focus(0, 0);
    assert!(first_ja(&e).seg_candidates.is_empty());
}

#[test]
fn katakana_spelling_of_a_polite_ending_is_not_offered_beside_its_hiragana() {
    // Mozc lists シマス as a word; 検討をシマス only crowds out real alternatives
    let mut e = Engine::new(model());
    e.push_str("kenntouwosimasu");
    let ja = first_ja(&e);
    assert_eq!(ja.text, "検討をします");
    // (the whole-run katakana form ケントウヲシマス is a different candidate)
    assert!(ja.candidates.iter().all(|c| !c.contains("をシマス")), "{:?}", ja.candidates);
    assert!(ja.candidates.contains(&"健闘をします".to_string()), "{:?}", ja.candidates);
}

#[test]
fn katakana_words_that_end_like_a_verb_stay_when_no_hiragana_twin_is_there() {
    // アノニマス is a real word: its hiragana form is not a candidate
    let mut e = Engine::new(model());
    e.push_str("anonimasu");
    let ja = first_ja(&e);
    assert!(ja.candidates.iter().any(|c| c.contains("アノニマス")), "{:?}", ja.candidates);
}

// ---- aligning a committed text with the dictionary --------------------------------

fn aligned(kana: &str, surface: &str) -> Option<Vec<(String, usize)>> {
    let k: Vec<char> = kana.chars().collect();
    kswime::application::convert::align_words(model(), &k, surface)
        .map(|ws: Vec<kswime::application::convert::AlignedWord>| ws.into_iter().map(|w| (w.surface, w.kana_len)).collect())
}

#[test]
fn committed_text_splits_into_dictionary_words() {
    let got = aligned("かいぎをする", "会議をする").unwrap();
    assert_eq!(got, vec![("会議".to_string(), 3), ("を".to_string(), 1), ("する".to_string(), 2)]);
    // the part of speech comes along, so function words can be told apart
    let k: Vec<char> = "かいぎを".chars().collect();
    let words = kswime::application::convert::align_words(model(), &k, "会議を").unwrap();
    assert!(!model().is_function(words[0].lid));
    assert!(model().is_function(words[1].lid));
    // a long word is one word, not its pieces
    assert_eq!(aligned("かいぎしつ", "会議室").unwrap(), vec![("会議室".to_string(), 5)]);
}

#[test]
fn a_text_the_dictionary_cannot_spell_is_not_aligned() {
    assert_eq!(aligned("かいぎ", "kaigi"), None);
    assert_eq!(aligned("かいぎ", "会議と"), None);
    assert_eq!(aligned("かいぎをする", "会議をした"), None);
    assert_eq!(aligned("", ""), Some(vec![]));
}

// ---- learning what was chosen ------------------------------------------------------

/// Type `typed`, pick the candidate whose text is `wanted`, commit.
fn choose_and_commit(e: &mut Engine, typed: &str, wanted: &str) {
    e.clear();
    e.push_str(typed);
    let ja = first_ja(e);
    let at = ja.candidates.iter().position(|c| c == wanted).unwrap_or_else(|| panic!("{wanted} not offered: {:?}", ja.candidates));
    assert!(e.select_candidate(0, at));
    e.commit();
}

#[test]
fn a_chosen_candidate_comes_first_next_time() {
    let mut e = Engine::new(model());
    assert_eq!(convert_with(&mut e, "kaigi"), "会議");
    choose_and_commit(&mut e, "kaigi", "懐疑");
    assert_eq!(convert_with(&mut e, "kaigi"), "懐疑");
}

#[test]
fn a_learned_word_applies_inside_another_sentence() {
    let mut e = Engine::new(model());
    choose_and_commit(&mut e, "kaigi", "懐疑");
    assert_eq!(convert_with(&mut e, "kaiginitsuite"), "懐疑について");
}

fn candidates_now(e: &mut Engine, typed: &str) -> Vec<String> {
    e.clear();
    e.push_str(typed);
    first_ja(e).candidates
}

#[test]
fn prediction_puts_the_users_words_first() {
    let mut e = Engine::new(model());
    e.set("predict", 5.0);
    let before = candidates_now(&mut e, "kaigi");
    assert!(before.iter().position(|c| c == "会議録").unwrap() > 1, "{before:?}");
    choose_and_commit(&mut e, "kaigi", "会議録");
    let after = candidates_now(&mut e, "kaigi");
    assert_eq!(after[1], "会議録", "{after:?}");
}

#[test]
fn prediction_follows_the_word_before() {
    let mut e = Engine::new(model());
    e.set("predict", 5.0);
    // 会議録 twice after 定例, 会議室 twice on its own: equally often, so only the word before tells them apart
    for _ in 0..2 {
        e.reset_context();
        e.clear();
        e.push_str("teirei");
        e.commit();
        choose_and_commit(&mut e, "kaigi", "会議録");
        e.reset_context();
        choose_and_commit(&mut e, "kaigi", "会議室");
    }
    e.reset_context();
    let alone = candidates_now(&mut e, "kaigi");
    assert_eq!(alone[1], "会議室", "{alone:?}");
    e.reset_context();
    e.clear();
    e.push_str("teirei");
    e.commit();
    let after = candidates_now(&mut e, "kaigi");
    assert_eq!(after[1], "会議録", "{after:?}");
}

#[test]
fn commit_as_selects_the_candidates_of_the_expected_text() {
    let mut e = Engine::new(model());
    e.push_str("kinou");
    // "きのう" converts to 機能 by default; the text the user wanted is 昨日
    assert!(first_ja(&e).candidates.contains(&"昨日".to_string()));
    assert!(e.commit_as("昨日"));
    let h = e.history();
    let h = h.lock().unwrap();
    assert!(h.bias(&"きのう".chars().collect::<Vec<_>>(), "昨日") > 0);
    drop(h);
    assert_eq!(convert_with(&mut e, "kinou"), "昨日");
    // text no candidate spells is committed as it is, and said so
    e.clear();
    e.push_str("kinou");
    assert!(!e.commit_as("存在しない文"));
}

#[test]
fn a_bunsetsu_pick_is_remembered() {
    let mut e = Engine::new(model());
    e.push_str(LONG_RUN);
    let k = segment_showing(&mut e, "全文にして");
    let at = first_ja(&e).seg_candidates.iter().position(|c| c == "前文にして").unwrap();
    assert!(e.select_segment_candidate(0, k, at));
    assert_eq!(first_ja(&e).text, "機関の構成確認に商法を前文にして解釈");
    e.commit();
    assert_eq!(convert_with(&mut e, LONG_RUN), "機関の構成確認に商法を前文にして解釈");
}

#[test]
fn choosing_the_default_again_takes_the_bias_back() {
    let mut e = Engine::new(model());
    choose_and_commit(&mut e, "kaigi", "懐疑");
    choose_and_commit(&mut e, "kaigi", "会議");
    assert_eq!(convert_with(&mut e, "kaigi"), "会議");
}

#[test]
fn secret_mode_learns_no_choice() {
    let mut e = Engine::new(model());
    e.learning_paused = true;
    choose_and_commit(&mut e, "kaigi", "懐疑");
    e.learning_paused = false;
    assert_eq!(convert_with(&mut e, "kaigi"), "会議");
}

#[test]
fn an_empty_history_changes_no_candidate() {
    // the converter with no history is the converter of before
    for typed in ["kaigi", "kyouhakaigiwosuru", "mitsumoriwoexceldetsukutta", "kikannnokouseikakuninnisyouhouwozenbunnnisitekaisyaku"] {
        let mut e = Engine::new(model());
        e.push_str(typed);
        let from_session: Vec<String> = first_ja(&e).candidates;
        let kana: Vec<char> = first_ja(&e).kana.chars().collect();
        let plain: Vec<String> = convert_plain(model(), &kana, model().pos().bos, true, 8, true).into_iter().map(|c| c.surface).collect();
        let (a, b): (Vec<&String>, Vec<&String>) = (from_session.iter().take(4).collect(), plain.iter().take(4).collect());
        assert_eq!(a, b, "{typed}");
    }
}

fn convert_with(e: &mut Engine, typed: &str) -> String {
    e.clear();
    e.push_str(typed);
    let p = e.compose(true);
    e.render(&p)
}

// ---- prediction ----------------------------------------------------------------

#[test]
fn predict_scores_count_hits_by_rank() {
    use kswime::presentation::cli::{parse_opts, predict_scores};
    let scores = predict_scores(model(), &parse_opts(&[]), "kaigi\t会議室\t\nkaigi\t存在しない語\t\n# 注釈\n");
    assert_eq!(scores.cases(), 2);
    assert_eq!(scores.hits_at(10), 1);
    assert_eq!(scores.missed(), 1);
    assert!(scores.reciprocal_rank_mean() > 0.0 && scores.reciprocal_rank_mean() <= 0.5);
    // a target that is already the best candidate is rank 1
    let top = predict_scores(model(), &parse_opts(&[]), "kaigi\t会議\t\n");
    assert_eq!(top.hits_at(1), 1);
}

fn candidates_of(kb: &dyn kswime::Knowledge, predict: f64, typed: &str) -> Vec<String> {
    let mut e = Engine::new(kb);
    assert!(e.set("predict", predict));
    e.push_str(typed);
    first_ja(&e).candidates
}

#[test]
fn prediction_offers_longer_words_right_after_the_best_candidate() {
    let on = candidates_of(model(), 5.0, "kaigi");
    assert_eq!(on[0], "会議");
    let at = on.iter().position(|c| c == "会議室").unwrap_or_else(|| panic!("{on:?}"));
    assert!((1..=5).contains(&at), "{on:?}");
    // a prediction is a real candidate: choosing it makes it the text
    let mut e = Engine::new(model());
    e.set("predict", 5.0);
    e.push_str("kaigi");
    assert!(e.select_candidate(0, at));
    assert_eq!(first_ja(&e).text, "会議室");
}

#[test]
fn prediction_drops_words_that_would_need_a_different_sound() {
    // かいぎ + ょう is かいぎょう: ぎ is already one sound, ぎょ is another
    let on = candidates_of(model(), 5.0, "kaigi");
    assert_eq!(on[1], "会議室", "{on:?}");
    assert!(!on.contains(&"開業".to_string()) && !on.contains(&"改行".to_string()), "{on:?}");
}

#[test]
fn prediction_completes_the_last_bunsetsu_of_a_sentence() {
    let on = candidates_of(model(), 5.0, "kyouhakaigi");
    assert_eq!(on[0], "今日は会議");
    let at = on.iter().position(|c| c == "今日は会議室").unwrap_or_else(|| panic!("{on:?}"));
    assert!((1..=5).contains(&at), "{on:?}");
    // choosing it keeps the first half of the sentence as it was
    let mut e = Engine::new(model());
    e.set("predict", 5.0);
    e.push_str("kyouhakaigi");
    assert!(e.select_candidate(0, at));
    assert_eq!(first_ja(&e).text, "今日は会議室");
    // and a run that ends in a particle has no last word to complete
    let with_particle = candidates_of(model(), 5.0, "kyouhakaigiwo");
    let without = candidates_of(model(), 0.0, "kyouhakaigiwo");
    assert_eq!(with_particle, without);
}

#[test]
fn choosing_a_prediction_keeps_its_full_reading() {
    for (typed, wanted, reading) in [("kaigi", "会議室", "かいぎしつ"), ("kyouhakaigi", "今日は会議室", "きょうはかいぎしつ")] {
        let mut e = Engine::new(model());
        e.set("predict", 5.0);
        e.push_str(typed);
        let at = first_ja(&e).candidates.iter().position(|c| c == wanted).unwrap();
        assert!(e.select_candidate(0, at));
        let p = first_ja(&e);
        assert_eq!(p.predicted_reading.as_deref(), Some(reading), "{typed}");
    }
    // an ordinary candidate has nothing to add to the kana that was typed
    let mut e = Engine::new(model());
    e.set("predict", 5.0);
    e.push_str("kaigi");
    assert_eq!(first_ja(&e).predicted_reading, None);
}

#[test]
fn prediction_ranks_a_wider_pool_by_what_the_word_costs_after_the_one_before() {
    // by word cost alone 会議資料・会議録 fall outside the five shown
    let on = candidates_of(model(), 5.0, "kaigi");
    for word in ["会議室", "会議中", "会議資料", "会議録"] {
        assert!(on[1..=5].contains(&word.to_string()), "{word} not predicted: {on:?}");
    }
}

#[test]
fn an_empty_context_from_the_host_forgets_the_word_before() {
    let mut e = Engine::new(model());
    e.set("predict", 5.0);
    // as in prediction_follows_the_word_before: only the word before tells 会議録 from 会議室
    for _ in 0..2 {
        e.reset_context();
        e.clear();
        e.push_str("teirei");
        e.commit();
        choose_and_commit(&mut e, "kaigi", "会議録");
        e.reset_context();
        choose_and_commit(&mut e, "kaigi", "会議室");
    }
    e.reset_context();
    e.clear();
    e.push_str("teirei");
    e.commit();
    // the caret now sits at the start of a new field: the host sends no text before it
    e.set_context_from_text("");
    let at_field_start = candidates_now(&mut e, "kaigi");
    assert_eq!(at_field_start[1], "会議室", "{at_field_start:?}");
}

#[test]
fn completions_carry_their_reading_and_skip_a_small_kana_continuation() {
    let prefix: Vec<char> = "かいぎ".chars().collect();
    let found = model().completions(&prefix, 50);
    assert!(found.iter().any(|c| c.reading == "かいぎしつ" && c.entry.surface == "会議室"));
    assert!(found.iter().all(|c| c.reading.starts_with("かいぎ") && c.reading.chars().count() > 3));
    assert!(found.iter().all(|c| !c.reading.starts_with("かいぎょ")), "{:?}", found.iter().map(|c| &c.reading).collect::<Vec<_>>());
}

#[test]
fn prediction_is_off_by_default_and_keeps_the_rest_of_the_list() {
    let off = candidates_of(model(), 0.0, "kaigi");
    assert!(!off.contains(&"会議室".to_string()), "{off:?}");
    let on = candidates_of(model(), 5.0, "kaigi");
    for c in &off {
        assert!(on.contains(c), "{c} lost: {on:?}");
    }
}

#[test]
fn prediction_waits_for_two_kana() {
    assert_eq!(candidates_of(model(), 5.0, "ka"), candidates_of(model(), 0.0, "ka"));
}

#[test]
fn prediction_includes_the_users_own_words() {
    let kb = WithUserWords::new(model(), &user_dictionary::parse("つまののぶお\t妻野信夫\t固有名詞\n"));
    let on = candidates_of(&kb, 5.0, "tsumano");
    assert!(on.contains(&"妻野信夫".to_string()), "{on:?}");
}

// ---- user dictionary --------------------------------------------------------

fn convert_with_words(tsv: &str, text: &str) -> (String, Vec<String>) {
    let kb = WithUserWords::new(model(), &user_dictionary::parse(tsv));
    let mut e = Engine::new(&kb);
    e.push_str(text);
    let p = e.compose(true);
    let ja = p.iter().find(|p| p.lang == Lang::Ja);
    (e.render(&p), ja.map(|j| j.candidates.clone()).unwrap_or_default())
}

#[test]
fn user_word_unknown_to_the_dictionary_is_converted() {
    // 固有名詞は辞書に無いので、登録が無ければ漢字にならない
    let (plain, _) = convert_with_words("", "tsumanosanwoyobu");
    assert!(!plain.contains("妻野"), "{plain}");
    let (with, _) = convert_with_words("つまの\t妻野\n", "tsumanosanwoyobu");
    assert!(with.starts_with("妻野"), "{with}");
}

#[test]
fn user_word_goes_first_among_the_same_reading_and_keeps_the_rest() {
    let (plain, _) = convert_with_words("", "kenntou");
    assert_eq!(plain, "検討");
    let (with, cands) = convert_with_words("けんとう\t拳闘\n", "kenntou");
    assert_eq!(with, "拳闘");
    assert!(cands.contains(&"検討".to_string()), "{cands:?}");
}

#[test]
fn user_word_may_be_latin_and_takes_a_katakana_reading() {
    let (with, _) = convert_with_words("アザアル\tAZALLY\n", "azaaruwomiru");
    assert!(with.starts_with("AZALLY"), "{with}");
}

#[test]
fn user_dictionary_text_is_parsed_leniently() {
    let words = user_dictionary::parse("# 注釈\n\nつまの\t妻野\nbad line without tab\nabc\t英字の読みは捨てる\nケント\t健人\n");
    let got: Vec<(&str, &str)> = words.iter().map(|w| (w.reading.as_str(), w.surface.as_str())).collect();
    assert_eq!(got, vec![("つまの", "妻野"), ("けんと", "健人")]);
}

#[test]
fn user_word_part_of_speech_is_the_third_column() {
    let words = user_dictionary::parse("あ\t亜\nい\t伊\t名詞\nう\t宇\t固有名詞\nえ\t絵\tサ変名詞\nお\t尾\t動詞\n");
    let got: Vec<UserPos> = words.iter().map(|w| w.pos).collect();
    // the unknown part of speech drops only its own line
    assert_eq!(got, vec![UserPos::Noun, UserPos::Noun, UserPos::Proper, UserPos::SahenNoun]);
}

#[test]
fn user_word_takes_the_part_of_speech_it_was_given() {
    let pos = model().pos();
    for (name, want) in [("名詞", pos.noun_general), ("固有名詞", pos.noun_proper), ("サ変名詞", pos.noun_sahen)] {
        let kb = WithUserWords::new(model(), &user_dictionary::parse(&format!("つまの\t妻野\t{name}\n")));
        let reading: Vec<char> = "つまの".chars().collect();
        let entry = kb.lookup(&reading).iter().find(|e| e.surface == "妻野").copied().unwrap();
        assert_eq!((entry.lid, entry.rid), (want, want), "{name}");
    }
}

#[test]
fn a_word_is_added_to_the_dictionary_text_once() {
    // 空の辞書にも、改行で終わらない辞書にも 1 行で足す
    assert_eq!(user_dictionary::add("", "つまの", "妻野").as_deref(), Some("つまの\t妻野\n"));
    assert_eq!(user_dictionary::add("# 注釈\nあ\t亜", "つまの", "妻野").as_deref(), Some("# 注釈\nあ\t亜\nつまの\t妻野\n"));
    // 同じ組は二度書かない。読みはカタカナでも同じ語
    let text = "つまの\t妻野\t固有名詞\n";
    assert_eq!(user_dictionary::add(text, "つまの", "妻野").as_deref(), Some(text));
    assert_eq!(user_dictionary::add(text, "ツマノ", " 妻野 ").as_deref(), Some(text));
    // 同じ読みの別の表記は足す
    assert!(user_dictionary::add(text, "つまの", "妻乃").unwrap().ends_with("つまの\t妻乃\n"));
    // 辞書の行にならない組は書かない
    for (reading, surface) in [("", "妻野"), ("つまの", ""), ("tsumano", "妻野"), ("つまの", "妻\t野"), ("つまの", "妻\n野"), ("つまの", "# 妻野")] {
        assert_eq!(user_dictionary::add(text, reading, surface), None, "{reading:?} {surface:?}");
    }
    // 足した辞書はそのまま読める
    let added = user_dictionary::add("", "つまの", "妻野").unwrap();
    let (with, _) = convert_with_words(&added, "tsumanosanwoyobu");
    assert!(with.starts_with("妻野"), "{with}");
}

#[test]
fn ffi_registers_the_reading_of_one_bunsetsu() {
    use kswime::presentation::ffi::*;
    use std::ffi::CStr;
    let s = |p: *const std::ffi::c_char| unsafe { CStr::from_ptr(p) }.to_str().unwrap().to_string();
    let e = ksw_new();
    unsafe {
        ksw_set_user_dictionary(e, c"".as_ptr());
        ksw_push(e, c"kyouhaiitenkidesune".as_ptr());
        let n = ksw_compose(e, 1);
        assert_eq!(n, 1);
        // 文節の読みをつなぐと、語全体の読みになる
        let segs = ksw_piece_segment_count(e, 0);
        assert!(segs > 1, "{segs}");
        let joined: String = (0..segs).map(|j| s(ksw_piece_segment_kana(e, 0, j))).collect();
        assert_eq!(joined, s(ksw_piece_kana(e, 0)));
        assert_eq!(s(ksw_piece_segment_kana(e, 0, 0)), "きょうは");
        // 範囲外の文節は語全体、日本語でない語は空
        assert_eq!(s(ksw_piece_segment_kana(e, 0, 99)), s(ksw_piece_kana(e, 0)));
        assert_eq!(s(ksw_piece_segment_kana(e, 7, 0)), "");
        // 登録して辞書を渡し直すと、打ってあった文がその語で変換される
        ksw_clear(e);
        ksw_push(e, c"tsumanosanwoyobu".as_ptr());
        ksw_compose(e, 1);
        assert!(!s(ksw_rendered(e)).contains("妻野"));
        let text = s(ksw_user_dictionary_add(e, c"".as_ptr(), c"つまの".as_ptr(), c"妻野".as_ptr()));
        assert_eq!(text, "つまの\t妻野\n");
        let c = std::ffi::CString::new(text).unwrap();
        ksw_set_user_dictionary(e, c.as_ptr());
        ksw_compose(e, 1);
        assert!(s(ksw_rendered(e)).starts_with("妻野"), "{}", s(ksw_rendered(e)));
        assert_eq!(s(ksw_user_dictionary_add(e, c"".as_ptr(), c"tsumano".as_ptr(), c"妻野".as_ptr())), "");
        ksw_set_user_dictionary(e, c"".as_ptr());
        ksw_free(e);
    }
}

#[test]
fn ffi_user_dictionary_reaches_the_engine_and_can_be_taken_away() {
    use kswime::presentation::ffi::*;
    use std::ffi::CStr;
    fn typed(e: *mut KswEngine) -> String {
        unsafe {
            ksw_clear(e);
            ksw_push(e, c"tsumanosanwoyobu".as_ptr());
            ksw_compose(e, 1);
            CStr::from_ptr(ksw_rendered(e)).to_str().unwrap().to_string()
        }
    }
    let e = ksw_new();
    unsafe { ksw_set_user_dictionary(e, c"つまの\t妻野\n".as_ptr()) };
    assert!(typed(e).starts_with("妻野"));
    // the same text again reuses the built dictionary
    unsafe { ksw_set_user_dictionary(e, c"つまの\t妻野\n".as_ptr()) };
    assert!(typed(e).starts_with("妻野"));
    // an empty text takes the words away
    unsafe { ksw_set_user_dictionary(e, c"".as_ptr()) };
    assert!(!typed(e).contains("妻野"));
    unsafe { ksw_free(e) };
}

#[test]
fn ffi_engines_share_one_history_and_it_can_be_saved_and_erased() {
    use kswime::presentation::ffi::*;
    use std::ffi::CStr;
    fn typed(e: *mut KswEngine) -> String {
        unsafe {
            ksw_clear(e);
            ksw_push(e, c"kaigi".as_ptr());
            ksw_compose(e, 1);
            CStr::from_ptr(ksw_rendered(e)).to_str().unwrap().to_string()
        }
    }
    let (a, b) = (ksw_new(), ksw_new());
    unsafe { ksw_reset_learning(a) };
    assert_eq!(typed(b), "会議");
    // the history loaded through one engine is the history of the other
    unsafe { ksw_import_history(a, c"# kswime history v1\n#tick\t1\nw\tかいぎ\t懐疑\t3878\t1\t1\n".as_ptr()) };
    assert_eq!(typed(b), "懐疑");
    // and what one engine writes out is what the other has
    let saved = unsafe { CStr::from_ptr(ksw_export_history(b)) }.to_str().unwrap().to_string();
    assert!(saved.contains("w\tかいぎ\t懐疑\t3878"), "{saved}");
    // resetting one engine's own learning (weights, token memory) leaves the shared history alone:
    // every controller does it when it notices an erase, and none may wipe what was learned since
    unsafe { ksw_reset_learning(b) };
    assert_eq!(typed(a), "懐疑");
    // erasing the history is its own call, made once, and forgets it for both
    unsafe { ksw_clear_history(b) };
    assert_eq!(typed(a), "会議");
    assert_eq!(typed(b), "会議");
    unsafe {
        ksw_free(a);
        ksw_free(b);
    }
}

#[test]
fn user_dictionary_leaves_other_conversions_alone() {
    let (with, _) = convert_with_words("つまの\t妻野\n", "mitsumoriwoexceldetsukutta");
    assert_eq!(with, "見積もりをexcelで作った");
}

// ---- learning --------------------------------------------------------------

#[test]
fn forcing_a_language_moves_the_weights_and_sticks() {
    // with no cost on upper-case keystrokes inside Japanese (the weight as it
    // was before 2026-11-14), a capitalised abbreviation is read as kana; the
    // user's correction is what teaches the cost
    assert_eq!(convert("AInituite"), "AIについて");
    let mut e = Engine::new(model());
    e.set("UPPER_IN_JA", 0.0);
    e.push_str("AInituite");
    assert_eq!(e.render(&e.compose(true)), "愛について");
    let before = e.weights().clone();
    let (tok, lang) = e.toggle_last_language().unwrap(); // flips "AInituite" as one run → En
    assert_eq!(lang, Lang::En);
    assert_eq!(tok, "AInituite");
    // the user wanted only "AI" English: force the range explicitly
    e.clear();
    e.push_str("AInituite");
    e.force_language(0, 2, Lang::En);
    assert_eq!(e.render(&e.compose(true)), "AIについて");
    assert_ne!(e.weights(), &before, "perceptron step happened");
    assert!(e.weights().w[kswime::application::weights::feat::UPPER_IN_JA] > 0.0, "upper-case inside Japanese became costly");
    // a fresh buffer in the same session benefits from the learned weight
    e.commit();
    e.reset_context();
    e.push_str("DXnosoudan");
    assert_eq!(e.render(&e.compose(true)), "DXの相談");
}

#[test]
fn token_memory_survives_sessions() {
    let mut e = Engine::new(model());
    e.push_str("repo");
    assert_eq!(e.render(&e.compose(true)), "レポ", "unlearned baseline");
    e.toggle_last_language();
    assert_eq!(e.render(&e.compose(true)), "repo");
    let store = kswime::infrastructure::MemoryStore(std::cell::RefCell::new(Vec::new()));
    e.save_corrections(&store).unwrap();
    let mut e2 = Engine::new(model());
    e2.load_corrections(&store);
    e2.push_str("repo");
    assert_eq!(e2.render(&e2.compose(true)), "repo");
}

#[test]
fn learning_from_expected_renderings() {
    let mut e = Engine::new(model());
    e.push_str("I love sushi");
    assert_ne!(e.render(&e.compose(true)), "I love sushi", "unlearned baseline reads sushi as Japanese");
    assert!(e.learn_from_expected("I love sushi"));
    assert!(e.learner().updates >= 1);
    e.clear();
    e.push_str("I love sushi");
    // the weights moved towards English continuation; the same input is now
    // either right or closer (lower correction count)
    let a = e.analyze_final();
    assert!(a.p_en[8] > 0.3);
}

// ---- engine mechanics --------------------------------------------------------

#[test]
fn commit_carries_context() {
    let mut e = Engine::new(model());
    e.push_str("it is the ");
    e.commit();
    e.push_str("same");
    assert_eq!(e.render(&e.compose(true)), "same");
    let mut e = Engine::new(model());
    e.push_str("uminonakani");
    e.commit();
    e.push_str("same");
    assert_eq!(e.compose(true)[0].kana, "さめ");
}

#[test]
fn typing_keeps_short_tail_undecided() {
    // the judge itself still leaves a short tail undecided ...
    let mut e = Engine::new(model());
    e.push_str("Please re");
    let a = e.analyze();
    assert!(a.segments.last().unwrap().pending);
    assert!(a.p_en[8] > 0.5);
    // ... but the screen shows what Enter would commit, with the short last
    // word marked tentative
    let p = e.compose(false);
    assert_eq!(e.render(&p), e.render(&e.compose(true)));
    assert!(p.last().unwrap().confidence >= 1);
    let mut e = Engine::new(model());
    e.push_str("kaigihazo");
    assert_eq!(e.render(&e.compose(false)), "会議はぞ");
}

#[test]
fn per_keystroke_posterior_and_confidence() {
    let mut e = Engine::new(model());
    e.push_str("kaigihazoomdeyarimasu");
    let a = e.analyze_final();
    assert!(a.p_en[..7].iter().all(|p| *p < 0.1), "かいぎは");
    assert!(a.p_en[7..11].iter().all(|p| *p > 0.9), "zoom");
    assert!(a.p_en[11..].iter().all(|p| *p < 0.1), "でやります");
    assert_eq!(a.stable_prefix(0.9), 21);
    assert!(e.compose_from(&a).iter().all(|p| p.confidence == 0));
    assert!(e.explain(&a).len() >= 4);
}

#[test]
fn after_context_is_a_feature() {
    let mut e = Engine::new(model());
    e.set_context_after("は好きです");
    e.push_str("sushi");
    let a = e.analyze_final();
    assert!(a.features[kswime::application::weights::feat::AFTER_JA] == 0.0 || a.segments[0].lang == Lang::En);
}

#[test]
fn case_file_baseline() {
    // the rolled-back model is documented at ≥ 85 % exact on the own cases;
    // the learned behaviour is measured with `kswime eval --online`
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/cases.tsv");
    let text = std::fs::read_to_string(path).unwrap();
    let (mut ok, mut n) = (0, 0);
    for line in text.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() < 3 {
            continue;
        }
        n += 1;
        let mut e = Engine::new(model());
        if let Some(b) = f.get(3) {
            if !b.is_empty() {
                e.set_context_from_text(b);
            }
        }
        e.push_str(f[1]);
        let p = e.compose(true);
        let k: String = p.iter().map(|p| if p.lang == Lang::Ja { p.kana.clone() } else { p.text.clone() }).collect();
        let norm = |s: &str| s.chars().filter(|c| !c.is_whitespace()).map(|c| c.to_ascii_lowercase()).collect::<String>();
        if norm(&k) == norm(f[2]) || norm(&e.render(&p)) == norm(f[2]) {
            ok += 1;
        }
    }
    assert!(ok as f64 / n as f64 >= 0.85, "{ok}/{n}");
}

#[test]
fn secret_mode_pauses_learning() {
    let mut e = Engine::new(model());
    e.learning_paused = true;
    e.push_str("repo");
    let before = e.weights().clone();
    e.toggle_last_language();
    assert_eq!(e.render(&e.compose(true)), "repo", "the correction still applies to this composition");
    assert_eq!(e.weights(), &before, "but no weight moved");
    assert!(e.corrections().is_empty(), "and no token was remembered");
    assert!(!e.learn_from_expected("repo"));
}

// ---- learned weights must not drift into nonsense --------------------------

/// The a-priori structural costs (OOV, unknown kana, switches, …) are costs:
/// a negative one rewards every extra letter of an unknown English token, so
/// a long unknown string wins as one English word and nothing converts.
const STRUCTURAL_COSTS: [&str; 10] = [
    "EN_OOV", "EN_OOV_LETTER", "JA_UNKNOWN_FLAG", "JA_UNKNOWN_KANA", "SWITCH_JA_EN",
    "SWITCH_EN_JA", "EN_CONTINUE", "EN_SINGLE_LETTER", "PENDING_AFTER_JA", "PENDING_AFTER_EN",
];

#[test]
fn loading_a_drifted_weights_file_keeps_structural_costs_non_negative() {
    let mut e = Engine::new(model());
    e.weights_mut().load_tsv("EN_OOV_LETTER\t-800\nSWITCH_EN_JA\t-100\nEN_OOV\t-1\n");
    for name in STRUCTURAL_COSTS {
        let v = e.weights().get(name).unwrap();
        assert!(v >= 0.0, "{name} = {v}");
    }
}

#[test]
fn negative_structural_costs_from_a_real_profile_no_longer_swallow_the_sentence() {
    // The English structural weights of a profile where repeated boundary
    // nudges (Shift+Left/Right) had pushed EN_OOV_LETTER to -800.  Before the
    // floor, the whole string was one OOV English word ("exceldetukutta").
    let drifted = "EN_OOV\t4100\nEN_OOV_LETTER\t-800\nEN_BIAS\t-600\nSWITCH_EN_JA\t900\n";
    let mut e = Engine::new(model());
    e.weights_mut().load_tsv(drifted);
    e.push_str("mitumoriwoexceldetukutta");
    let p = e.compose(true);
    assert_eq!(e.render(&p), "見積もりをexcelで作った");
}

#[test]
fn the_strength_preset_and_other_learned_rewards_may_stay_negative() {
    let mut e = Engine::new(model());
    e.weights_mut().load_tsv("EN_BIAS\t-600\nCAPITAL_EN\t-300\nMORA_VIOLATION\t-200\n");
    assert_eq!(e.weights().get("EN_BIAS"), Some(-600.0));
    assert_eq!(e.weights().get("CAPITAL_EN"), Some(-300.0));
    assert_eq!(e.weights().get("MORA_VIOLATION"), Some(-200.0));
}

#[test]
fn a_perceptron_step_cannot_push_a_structural_cost_below_zero() {
    use kswime::application::weights::{feat, N_FEATURES};
    let mut w = Weights::default();
    let mut learner = Learner::default();
    // The gold path has more OOV letters than the prediction: the step lowers
    // EN_OOV_LETTER.  Repeat far past what a sane profile would see.
    let mut predicted = vec![0.0; N_FEATURES];
    let mut gold = vec![0.0; N_FEATURES];
    predicted[feat::EN_OOV_LETTER] = 1.0;
    gold[feat::EN_OOV_LETTER] = 4.0;
    for _ in 0..50 {
        learner.update(&mut w, &predicted, &gold);
    }
    assert!(w.w[feat::EN_OOV_LETTER] >= 0.0, "{}", w.w[feat::EN_OOV_LETTER]);
}

// ---- boundary nudges learn once, when the composition is settled -----------

const NUDGE_INPUT: &str = "mitumoriwoexceldetukutta";
/// `excel` starts at keystroke 11 (after "mitumoriwo").
const EXCEL_START: usize = 10;

/// Stretch the English word to the right one keystroke at a time, the way
/// repeated Shift+Right does.
fn nudge_english_right(e: &mut Engine, times: usize) {
    for n in 1..=times {
        e.nudge_language(EXCEL_START, EXCEL_START + 5 + n, Lang::En);
    }
}

#[test]
fn nudging_a_boundary_learns_nothing_until_the_composition_is_settled() {
    let mut e = Engine::new(model());
    e.push_str(NUDGE_INPUT);
    let (weights, updates) = (e.weights().clone(), e.learner().updates);
    nudge_english_right(&mut e, 4);
    assert_eq!(e.weights(), &weights, "no weight moved while nudging");
    assert_eq!(e.learner().updates, updates);
    assert!(e.corrections().is_empty(), "and no half-typed token was remembered");
    let shown = e.render(&e.compose(true));
    assert!(shown.contains("exceldetu"), "but the boundary did move: {shown}");
}

#[test]
fn many_nudges_make_exactly_one_update_and_remember_whole_words_only_on_commit() {
    let mut e = Engine::new(model());
    e.push_str(NUDGE_INPUT);
    let (weights, updates) = (e.weights().clone(), e.learner().updates);
    nudge_english_right(&mut e, 9);
    e.commit();
    assert_eq!(e.learner().updates, updates + 1, "exactly one perceptron step");
    assert_ne!(e.weights(), &weights, "and it moved the weights");
    // Stretched to the end, the English range covers the words the engine
    // sees there ("exceldetu", "kutta"): whole words, never the fragments
    // passed on the way (e, ex, exc, …), and all of them English.
    let learned = e.corrections();
    assert!(!learned.is_empty());
    for (token, bias) in &learned {
        assert!(token.chars().count() >= 3, "fragment remembered: {token:?}");
        assert!(*bias < 0, "{token:?} was moved to English, got {bias}");
    }
}

#[test]
fn entering_secret_mode_after_nudging_keeps_the_weights_still_on_commit() {
    let mut e = Engine::new(model());
    e.push_str(NUDGE_INPUT);
    let weights = e.weights().clone();
    nudge_english_right(&mut e, 4);
    e.learning_paused = true; // the menu toggle, then Return
    e.commit();
    assert_eq!(e.weights(), &weights, "secret mode: no weight moves");
    assert!(e.corrections().is_empty());
}

#[test]
fn shrinking_a_word_never_remembers_a_fragment() {
    let mut e = Engine::new(model());
    e.push_str(NUDGE_INPUT);
    // Shift+Left on `excel`: its last keystroke goes to the other language.
    // `l` cannot be Japanese, so the display does not change.
    e.nudge_language(EXCEL_START + 4, EXCEL_START + 5, Lang::Ja);
    e.commit();
    assert!(e.corrections().is_empty(), "no fragment such as \"l\" or \"el\": {:?}", e.corrections());
}

#[test]
fn growing_then_shrinking_remembers_whole_words_only() {
    let mut e = Engine::new(model());
    e.push_str(NUDGE_INPUT);
    nudge_english_right(&mut e, 2);
    e.nudge_language(EXCEL_START + 6, EXCEL_START + 7, Lang::Ja);
    e.commit();
    for (token, _) in e.corrections() {
        assert!(token.chars().count() >= 3, "a one- or two-letter fragment was remembered: {token:?}");
    }
}

#[test]
fn forcing_a_word_after_nudging_it_is_learned_once_not_twice() {
    // Shift+Right a few times, then F6/F10 on the same range: the forced word
    // is learned by force_language itself; settling must not count it again.
    let mut e = Engine::new(model());
    e.push_str(NUDGE_INPUT);
    nudge_english_right(&mut e, 3);
    let updates = e.learner().updates;
    let forced = e.force_language(EXCEL_START, EXCEL_START + 8, Lang::En);
    assert_eq!(forced, "exceldet");
    let after_force = (e.learner().updates, e.weights().clone(), e.corrections());
    e.commit();
    assert_eq!(after_force.0, updates + 1, "force_language took its own single step");
    assert_eq!(e.learner().updates, after_force.0, "and commit added no second step");
    assert_eq!(e.weights(), &after_force.1);
    assert_eq!(e.corrections(), after_force.2, "no token remembered twice");
}

#[test]
fn erasing_learning_discards_a_pending_boundary_adjustment() {
    let mut e = Engine::new(model());
    e.push_str(NUDGE_INPUT);
    nudge_english_right(&mut e, 4);
    e.discard_pending_learning(); // what "erase all learning" calls
    let weights = e.weights().clone();
    e.commit();
    assert_eq!(e.weights(), &weights, "the erased profile stays erased");
    assert!(e.corrections().is_empty());
}

#[test]
fn a_boundary_adjustment_made_in_secret_mode_never_leaks_into_a_later_one() {
    let mut e = Engine::new(model());
    e.push_str(NUDGE_INPUT);
    e.learning_paused = true;
    nudge_english_right(&mut e, 4); // private
    e.learning_paused = false;
    let weights = e.weights().clone();
    // A no-op adjustment (already Japanese) must not drag the private one along.
    e.nudge_language(0, 2, Lang::Ja);
    e.commit();
    assert_eq!(e.weights(), &weights);
}

#[test]
fn clearing_the_composition_discards_the_nudges() {
    let mut e = Engine::new(model());
    e.push_str(NUDGE_INPUT);
    let weights = e.weights().clone();
    nudge_english_right(&mut e, 5);
    e.clear();
    e.push_str("kyou");
    e.commit();
    assert_eq!(e.weights(), &weights);
    assert!(e.corrections().is_empty());
}

#[test]
fn backspace_after_nudging_discards_the_nudges() {
    let mut e = Engine::new(model());
    e.push_str(NUDGE_INPUT);
    let weights = e.weights().clone();
    nudge_english_right(&mut e, 3);
    e.backspace();
    e.commit();
    assert_eq!(e.weights(), &weights);
    assert!(e.corrections().is_empty());
}

#[test]
fn typing_on_after_nudging_settles_the_nudges() {
    let mut e = Engine::new(model());
    e.push_str(NUDGE_INPUT);
    nudge_english_right(&mut e, 3);
    e.push('x');
    assert_eq!(e.corrections().len(), 1, "typing on ends the operation and learns it once");
}

#[test]
fn nudging_in_secret_mode_still_moves_the_boundary_but_never_learns() {
    let mut e = Engine::new(model());
    e.learning_paused = true;
    e.push_str(NUDGE_INPUT);
    let weights = e.weights().clone();
    nudge_english_right(&mut e, 4);
    e.commit();
    assert_eq!(e.weights(), &weights);
    assert!(e.corrections().is_empty());
}

// ---- a bunsetsu boundary the user forces inside one Japanese run ------------

/// N-best surfaces of `kana` with the given forced cuts (kana positions: a
/// bunsetsu boundary is forced right before each).
fn surfaces_with_cuts(kana: &str, cuts: &[usize]) -> Vec<String> {
    let chars: Vec<char> = kana.chars().collect();
    let kb = model();
    convert_with_cuts(kb, &chars, kb.pos().bos, true, 8, true, cuts).into_iter().map(|c| c.surface).collect()
}

#[test]
fn a_forced_cut_stops_a_word_from_straddling_it() {
    // しんかんせん is best converted as one word, 新幹線 (positions 0..6).
    assert_eq!(surfaces_with_cuts("しんかんせん", &[])[0], "新幹線");
    let cut = surfaces_with_cuts("しんかんせん", &[3]);
    assert_ne!(cut[0], "新幹線", "no word may cross the boundary between しんかん and せん: {cut:?}");
}

#[test]
fn a_cut_where_the_grammar_already_splits_keeps_the_best_candidate() {
    let free = surfaces_with_cuts("ふるさとのやま", &[]);
    assert_eq!(free[0], "ふるさとの山");
    // ふるさとの | やま: a particle ends its bunsetsu, so this boundary is
    // already the grammar's.  Only the best candidate is guaranteed to stay:
    // lower ones that straddled the cut are gone, which is what a cut means.
    let cut = surfaces_with_cuts("ふるさとのやま", &[5]);
    assert_eq!(cut[0], free[0], "free {free:?} / cut {cut:?}");
}

#[test]
fn a_cut_applies_even_where_the_grammar_would_continue_the_bunsetsu() {
    // ふるさと | のやま: the grammar keeps の with ふるさと.  Forcing a boundary
    // there makes の start a bunsetsu, which changes the best reading.
    let free = surfaces_with_cuts("ふるさとのやま", &[]);
    let cut = surfaces_with_cuts("ふるさとのやま", &[4]);
    assert_ne!(cut[0], free[0], "free {free:?} / cut {cut:?}");
}

#[test]
fn without_cuts_the_new_entry_point_is_the_old_convert() {
    let chars: Vec<char> = "ふるさとのやま".chars().collect();
    let kb = model();
    let old: Vec<String> = convert_plain(kb, &chars, kb.pos().bos, true, 8, true).into_iter().map(|c| c.surface).collect();
    assert_eq!(surfaces_with_cuts("ふるさとのやま", &[]), old);
}

#[test]
fn cuts_at_the_ends_or_beyond_are_ignored() {
    let free = surfaces_with_cuts("しんかんせん", &[]);
    assert_eq!(surfaces_with_cuts("しんかんせん", &[0, 6, 7, 100]), free);
}

#[test]
fn plain_hiragana_and_katakana_stay_available_whatever_the_cuts() {
    let cut = surfaces_with_cuts("しんかんせん", &[3]);
    assert!(cut.contains(&"しんかんせん".to_string()), "{cut:?}");
    assert!(cut.contains(&"シンカンセン".to_string()), "{cut:?}");
}

// ---- the session keeps the cuts and applies them while composing -----------

const SHINKANSEN: &str = "shinkansen"; // しんかんせん; しんかん|せん is keystroke 7

fn shown(e: &Engine) -> String {
    e.render(&e.compose(true))
}

#[test]
fn a_cut_set_on_the_session_reaches_the_converter() {
    let mut e = Engine::new(model());
    e.push_str(SHINKANSEN);
    assert_eq!(shown(&e), "新幹線");
    assert!(e.set_cut(7, true));
    assert_ne!(shown(&e), "新幹線", "no word may cross しんかん|せん");
    assert!(e.set_cut(7, false));
    assert_eq!(shown(&e), "新幹線", "removing the cut restores the conversion");
}

#[test]
fn a_cut_in_the_middle_of_a_mora_or_outside_the_buffer_is_refused_or_ignored() {
    let mut e = Engine::new(model());
    e.push_str(SHINKANSEN);
    assert!(!e.set_cut(0, true), "no boundary before the first keystroke");
    assert!(!e.set_cut(SHINKANSEN.len(), true), "nor after the last");
    assert!(!e.set_cut(99, true));
    // sh|inkansen splits the mora し: storable, but it cannot be applied
    assert!(e.set_cut(1, true));
    assert_eq!(shown(&e), "新幹線");
}

#[test]
fn a_cut_survives_typing_on() {
    let mut e = Engine::new(model());
    e.push_str(SHINKANSEN);
    e.set_cut(7, true);
    e.push_str("ni");
    assert_eq!(e.cuts(), &[7]);
}

#[test]
fn backspace_drops_the_cuts_beyond_the_buffer() {
    let mut e = Engine::new(model());
    e.push_str(SHINKANSEN);
    e.set_cut(7, true);
    e.set_cut(9, true);
    e.backspace(); // 9 keystrokes left: a cut at 9 would be at the end
    assert_eq!(e.cuts(), &[7]);
}

#[test]
fn commit_and_clear_forget_the_cuts() {
    let mut e = Engine::new(model());
    e.push_str(SHINKANSEN);
    e.set_cut(7, true);
    e.commit();
    assert!(e.cuts().is_empty());
    e.push_str(SHINKANSEN);
    e.set_cut(7, true);
    e.clear();
    assert!(e.cuts().is_empty());
}

#[test]
fn a_cut_inside_an_english_word_changes_nothing() {
    let mut e = Engine::new(model());
    e.push_str("mitsumoriwoexceldetsukutta");
    let before = shown(&e);
    e.set_cut(13, true); // exc|el
    assert_eq!(shown(&e), before);
}

#[test]
fn setting_the_same_cut_twice_is_one_cut() {
    let mut e = Engine::new(model());
    e.push_str(SHINKANSEN);
    e.set_cut(7, true);
    e.set_cut(7, true);
    assert_eq!(e.cuts(), &[7]);
}

// ---- bunsetsu ends of the selected candidate, and moving a boundary ---------

const FURUSATO: &str = "hurusatonoyama"; // ふるさとのやま; ふるさとの|やま is keystroke 10

fn candidates_with_segs(kana: &str, cuts: &[usize]) -> Vec<kswime::Candidate> {
    let chars: Vec<char> = kana.chars().collect();
    let kb = model();
    convert_with_cuts(kb, &chars, kb.pos().bos, true, 8, true, cuts)
}

#[test]
fn every_candidate_reports_where_its_bunsetsu_end() {
    for c in candidates_with_segs("ふるさとのやま", &[]) {
        let last = c.segs.last().unwrap_or_else(|| panic!("{c:?} has no bunsetsu"));
        assert_eq!(last.kana, 7, "the last bunsetsu ends the run: {c:?}");
        assert_eq!(last.chars, c.surface.chars().count(), "{c:?}");
        assert!(c.segs.windows(2).all(|w| w[0].kana < w[1].kana && w[0].chars < w[1].chars), "{c:?}");
    }
}

#[test]
fn a_forced_cut_is_a_bunsetsu_end_of_the_best_candidate() {
    let best = &candidates_with_segs("ふるさとのやま", &[5])[0];
    assert_eq!(best.surface, "ふるさとの山");
    assert!(best.segs.iter().any(|s| s.kana == 5), "ふるさとの | やま: {:?}", best.segs);
}

#[test]
fn plain_kana_candidates_are_one_bunsetsu() {
    let all = candidates_with_segs("しんかんせん", &[]);
    let plain = all.iter().find(|c| c.surface == "しんかんせん").expect("plain hiragana is offered");
    assert_eq!(plain.segs.len(), 1);
    assert_eq!((plain.segs[0].kana, plain.segs[0].chars), (6, 6));
}

#[test]
fn a_japanese_piece_lists_its_bunsetsu_ends_as_keystrokes() {
    let mut e = Engine::new(model());
    e.push_str(FURUSATO);
    e.set_cut(10, true);
    let p = &e.compose(true)[0];
    assert_eq!(p.segs.last().map(|s| s.key_end), Some(p.end), "the last bunsetsu ends the piece");
    assert!(p.segs.iter().any(|s| s.key_end == 10), "the forced cut shows: {:?}", p.segs);
    assert_eq!(p.segs.last().map(|s| s.chars), Some(p.text.chars().count()));
}

#[test]
fn stepping_a_cut_back_moves_it_one_kana_earlier() {
    let mut e = Engine::new(model());
    e.push_str(FURUSATO);
    e.set_cut(10, true);
    assert_eq!(e.step_cut(10, false), Some(8), "ふるさとの | → ふるさと | の");
    assert_eq!(e.cuts(), &[8], "the old cut is replaced, not kept");
}

#[test]
fn stepping_a_cut_forward_moves_it_one_kana_later() {
    let mut e = Engine::new(model());
    e.push_str(FURUSATO);
    e.set_cut(10, true);
    assert_eq!(e.step_cut(10, true), Some(12), "ふるさとの | やま → ふるさとのや | ま");
    assert_eq!(e.cuts(), &[12]);
}

#[test]
fn stepping_from_a_boundary_the_grammar_made_adds_a_cut() {
    let mut e = Engine::new(model());
    e.push_str(FURUSATO);
    assert!(e.cuts().is_empty());
    assert_eq!(e.step_cut(10, false), Some(8));
    assert_eq!(e.cuts(), &[8]);
}

#[test]
fn a_cut_cannot_step_out_of_its_run() {
    let mut e = Engine::new(model());
    e.push_str(FURUSATO);
    assert_eq!(e.step_cut(FURUSATO.len(), true), None, "nothing after the last kana");
    e.push_str("daisuki"); // still one Japanese run, longer
    assert_eq!(e.step_cut(0, false), None, "nothing before the first kana");
}

#[test]
fn stepping_in_english_or_outside_the_buffer_does_nothing() {
    let mut e = Engine::new(model());
    e.push_str("mitsumoriwoexceldetsukutta");
    assert_eq!(e.step_cut(13, true), None, "exc|el is English");
    assert_eq!(e.step_cut(99, true), None);
    assert!(e.cuts().is_empty());
}

// ---- Enter commits what is on screen ----------------------------------------

/// Reported from daily use: the text shown while typing and the text Enter
/// inserted differed ("して" on screen, "site" inserted).  The while-typing
/// composition was built from a judgement with an undecided tail, the
/// committed one from the final judgement.  They are one judgement now.
#[test]
fn the_screen_shows_what_enter_commits() {
    // the last word is converted on screen, not left as a kana placeholder
    for (typed, want) in [("manngawoyomu", "漫画を読む"), ("amazondekatta", "アマゾンで買った"), ("dockerwoinstallshita", "dockerをinstallした")] {
        let mut e = Engine::new(model());
        e.push_str(typed);
        assert_eq!(e.render(&e.compose(false)), want, "{typed}");
        let committed = e.commit();
        assert_eq!(e.render(&committed), want, "{typed}");
    }
    // whatever the judgement is after English, screen and commit agree
    let mut e = Engine::new(model());
    e.set_context_from_text("the ");
    e.push_str("site");
    let shown = e.render(&e.compose(false));
    let committed = e.commit();
    assert_eq!(e.render(&committed), shown);
}

#[test]
fn shown_equals_committed_on_every_case_and_prefix() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/cases.tsv");
    let text = std::fs::read_to_string(path).unwrap();
    let mut checked = 0;
    for line in text.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() < 3 {
            continue;
        }
        let typed: Vec<char> = f[1].chars().collect();
        for n in 1..=typed.len() {
            let mut e = Engine::new(model());
            if let Some(b) = f.get(3) {
                if !b.is_empty() {
                    e.set_context_from_text(b);
                }
            }
            for c in &typed[..n] {
                e.push(*c);
            }
            let shown = e.render(&e.compose(false));
            let committed = e.commit();
            assert_eq!(e.render(&committed), shown, "{:?} after {} keys", f[1], n);
            checked += 1;
        }
    }
    assert!(checked > 1000);
}

// ---- a period between sentences is not the dot of a domain -------------------

#[test]
fn a_sentence_after_a_period_stays_japanese_while_it_is_typed() {
    // 2 文目の最初の数打鍵で、行全体がドメイン名（英字のまま）になっていた
    let mut e = Engine::new(model());
    e.push_str("syoutisimasita.");
    for c in "sessyonnsyuuryousimasu.".chars() {
        e.push(c);
        let shown = e.render(&e.compose(false));
        assert!(shown.starts_with("承知しました。"), "{:?} → {shown}", e.buffer_string());
    }
    assert_eq!(e.render(&e.compose(true)), "承知しました。セッション終了します。");
}

#[test]
fn a_short_word_after_a_period_does_not_make_the_line_a_domain() {
    for (typed, want) in [("kakuninsimasita.ok", "確認しました。ok"), ("arigatou.mata", "ありがとう。また")] {
        let mut e = Engine::new(model());
        e.push_str(typed);
        assert_eq!(e.render(&e.compose(true)), want, "{typed}");
    }
}

#[test]
fn domains_and_file_names_are_still_identifiers() {
    for typed in ["example.com", "main.rs", "node.js", "data.json", "foo.bar", "yahoo.co.jp", "toyama.lg.jp", "azally.jp", "www.google.com", "self.kb.romaji", "sushi.mata"] {
        let mut e = Engine::new(model());
        e.push_str(typed);
        assert_eq!(e.render(&e.compose(true)), typed);
    }
}

#[test]
fn forcing_an_identifier_to_japanese_reads_across_its_period() {
    // sushi は英単語でもあるので識別子のまま出る。F6 で日本語に直せる
    let mut e = Engine::new(model());
    e.push_str("sushi.mata");
    let n = e.buffer().len();
    e.force_language(0, n, Lang::Ja);
    let shown = e.render(&e.compose(true));
    assert!(shown.contains('。') && !shown.contains("sushi"), "{shown}");
    assert_eq!(e.corrections().len(), 1);
}

#[test]
fn forcing_what_cannot_be_read_changes_and_learns_nothing() {
    // example.com は日本語として読めない。表示は変わらず、訂正の記憶にも残らない
    let mut e = Engine::new(model());
    e.push_str("example.com");
    let before = e.weights().clone();
    let n = e.buffer().len();
    e.force_language(0, n, Lang::Ja);
    assert_eq!(e.render(&e.compose(true)), "example.com");
    assert!(e.corrections().is_empty(), "{:?}", e.corrections());
    assert!(e.weights().w == before.w);
}

// ---- taking learning back ------------------------------------------------------

#[test]
fn a_correction_in_a_composition_given_up_is_taken_back() {
    let mut e = Engine::new(model());
    let before = e.weights().clone();
    e.push_str("sushi.mata");
    let n = e.buffer().len();
    e.force_language(0, n, Lang::Ja);
    assert_eq!(e.corrections().len(), 1);
    // Esc: the host clears the composition and takes the lesson back
    e.clear();
    assert!(e.undo_learning());
    assert!(e.corrections().is_empty());
    assert!(e.weights().w == before.w);
    // nothing more to take back
    assert!(!e.undo_learning());
}

#[test]
fn a_commit_deleted_right_after_teaches_nothing() {
    use kswime::application::history::new_shared;
    let mut e = Engine::new(model());
    let shared = new_shared();
    e.set_history(shared.clone());
    // an earlier commit stays learned
    e.push_str("kaigi");
    e.commit();
    let kept = shared.lock().unwrap().to_tsv();
    assert!(kept.contains("会議"), "{kept}");
    // this one is deleted right after: its words and its correction go
    e.push_str("kenntousuru repo");
    let n = e.buffer().len();
    e.force_language(n - 4, n, Lang::Ja);
    e.commit();
    assert!(shared.lock().unwrap().to_tsv().contains("検討"));
    assert!(!e.corrections().is_empty());
    assert!(e.undo_learning());
    assert_eq!(shared.lock().unwrap().to_tsv(), kept);
    assert!(e.corrections().is_empty());
}

#[test]
fn typing_on_keeps_what_the_composition_before_taught() {
    let mut e = Engine::new(model());
    e.push_str("sushi.mata");
    let n = e.buffer().len();
    e.force_language(0, n, Lang::Ja);
    e.commit();
    // the next composition has begun: the lesson is the user's for good
    e.push('a');
    assert!(!e.undo_learning());
    assert_eq!(e.corrections().len(), 1);
}

#[test]
fn taking_learning_back_keeps_the_strength_setting() {
    let mut e = Engine::new(model());
    e.push_str("sushi.mata");
    let n = e.buffer().len();
    e.force_language(0, n, Lang::Ja);
    e.set_strength(kswime::Strength::Conservative);
    let bias = e.weights().w[kswime::application::weights::feat::EN_BIAS];
    assert!(e.undo_learning());
    assert_eq!(e.weights().w[kswime::application::weights::feat::EN_BIAS], bias);
}

#[test]
fn secret_mode_leaves_nothing_to_take_back() {
    let mut e = Engine::new(model());
    e.learning_paused = true;
    e.push_str("sushi.mata");
    let n = e.buffer().len();
    e.force_language(0, n, Lang::Ja);
    e.commit();
    assert!(!e.undo_learning());
}

// ---- which kana an n spells ------------------------------------------------------

#[test]
fn nn_before_a_vowel_is_read_the_way_the_dictionary_knows() {
    // IME の慣習どおり nn＋母音を「ん＋母音」と読む語
    for (typed, want) in [("genninn", "原因"), ("kaizennann", "改善案"), ("hanni", "範囲"), ("tanni", "単位"), ("zenninn", "全員"), ("rennai", "恋愛")] {
        assert_eq!(convert(typed), want, "{typed}");
    }
    // n を 1 つ省いた打ち方（こんにちは、あんない）も読める
    for (typed, want) in [("konnichiha", "こんにちは"), ("annai", "案内"), ("minnnade", "みんなで")] {
        assert_eq!(convert(typed), want, "{typed}");
    }
}

#[test]
fn a_single_n_before_a_vowel_spells_a_na_row_kana() {
    // いえ＋に を いえん＋い と読んで「胃炎以下得る」になっていた
    assert!(convert("ienikaeru").starts_with("家に"), "{}", convert("ienikaeru"));
    // (in a long sentence the looser reading can still win: the cost is kept
    // low because people do type 文面案 as bunmenan — see the typing log)
    assert_eq!(convert("kinen"), "記念");
    assert_eq!(convert("kinyuu"), "記入");
}

// ---- a long vowel left out in romaji ---------------------------------------------

#[test]
fn a_long_vowel_left_out_after_a_youon_is_put_back() {
    for (typed, want) in [("bucho", "部長"), ("shacho", "社長"), ("benkyo", "勉強"), ("jugyo", "授業"), ("ryoko", "旅行"), ("nyuryoku", "入力")] {
        assert_eq!(convert(typed), want, "{typed}");
    }
    assert_eq!(convert("yamadasanhabuchoninatta"), "山田さんは部長になった");
    assert_eq!(convert("jugyowoukeru"), "授業を受ける");
}

#[test]
fn a_word_that_reads_as_typed_is_not_given_a_long_vowel() {
    // 拗音のあとに う が無いのが正しい語
    for (typed, want) in [("jyosi", "女子"), ("kyoka", "許可"), ("kyonen", "去年"), ("syokuji", "食事"), ("kyori", "距離"), ("syorui", "書類"), ("chotto", "ちょっと")] {
        assert_eq!(convert(typed), want, "{typed}");
    }
    // 長音を打った語はそのまま
    assert_eq!(convert("jousi"), "上司");
    assert_eq!(convert("kyouka"), "強化");
}

#[test]
fn the_reading_as_typed_stays_among_the_candidates() {
    let cands = candidates_of(model(), 0.0, "bucho");
    assert_eq!(cands[0], "部長");
    assert!(cands.contains(&"ぶちょ".to_string()), "{cands:?}");
}

#[test]
fn a_place_name_typed_without_its_long_vowel_is_japanese_in_a_japanese_sentence() {
    // 判定層も、長音を補えば語になる読みを日本語として扱う
    assert_eq!(convert("kyotonotera"), "京都の寺");
    // 英文の中、単独、大文字始まりは英語のまま
    assert_eq!(convert("I live in tokyo"), "I live in tokyo");
    assert_eq!(convert("tokyo station"), "tokyo station");
    assert_eq!(convert("Kyoto"), "Kyoto");
}

// ---- capitals ---------------------------------------------------------------------

#[test]
fn an_all_capital_word_is_not_read_as_japanese() {
    // AI → 愛、IME → イメ、CI → し になっていた（大文字のコストの初期値が 0 だった）
    assert_eq!(convert("AI"), "AI");
    assert_eq!(convert("IMEnosousa"), "IMEの操作");
    assert_eq!(convert("noCIgadousasita"), "のCIが動作した");
    // 先頭だけ大文字の日本語（自動大文字化など）は日本語のまま
    assert_eq!(convert("Toukyouniiku"), "東京に行く");
    assert_eq!(convert("Kyouhaame"), "今日は雨");
}

// ---- a word may end at the first of a doubled consonant ---------------------------

#[test]
fn a_verb_stem_ending_in_a_small_tsu_is_found_inside_a_sentence() {
    // に・なっ・たり・する が読めず、nin + at（英語）+ たりする になっていた（実使用の記録から）
    let out = convert("ninattarisuru");
    assert!(!out.contains("at") && out.ends_with("ったりする"), "{out}");
    assert_eq!(convert("dameninattarisuru"), "だめになったりする");
    // 促音を含む普通の語はそのまま
    for (typed, want) in [("gakkou", "学校"), ("kitte", "切って"), ("kyoutoniitta", "京都に行った"), ("happyou", "発表"), ("zasshi", "雑誌")] {
        assert_eq!(convert(typed), want, "{typed}");
    }
}


#[test]
fn a_doubled_consonant_alone_is_not_a_small_tsu() {
    // the end point at the first of a doubled consonant (なっ|た) needs a
    // kana before it
    for typed in ["kk", "tt", "cc", "bcc", "www", "hhmm", "yyyy", "mmdd", "hmmm"] {
        let mut e = Engine::new(model());
        e.push_str(typed);
        assert_eq!(e.render(&e.compose(true)), typed);
    }
    let mut e = Engine::new(model());
    e.push_str("hitoniattarisuru");
    assert_eq!(e.render(&e.compose(true)), "人に会ったりする");
}

#[test]
fn a_typo_in_the_middle_is_fixed_without_retyping_the_rest() {
    let mut e = Engine::new(model());
    // かいご for かいぎ, with the rest of the sentence already typed
    e.push_str("asitanokaigonisankasimasu");
    let wrong = e.render(&e.compose(true));
    assert!(!wrong.contains("会議"), "{wrong}");
    // the caret after "kaigo": delete one keystroke, type the right one
    let at = "asitanokaigo".len();
    assert!(e.splice(at - 1, at, ""));
    assert!(e.splice(at - 1, at - 1, "i"));
    assert_eq!(e.buffer_string(), "asitanokaiginisankasimasu");
    assert_eq!(e.render(&e.compose(true)), "明日の会議に参加します");
    // a range outside the buffer changes nothing
    assert!(!e.splice(3, 99, "x"));
    assert!(!e.splice(5, 4, "x"));
    assert_eq!(e.buffer_string(), "asitanokaiginisankasimasu");
}

#[test]
fn a_forced_boundary_after_an_insertion_moves_with_its_keystrokes() {
    let mut e = Engine::new(model());
    e.push_str(LONG_RUN);
    let before = first_ja(&e).text;
    // typing at the front and deleting it again leaves the line as it was
    assert!(e.splice(0, 0, "a"));
    assert!(e.splice(0, 1, ""));
    assert_eq!(first_ja(&e).text, before);
}

#[test]
fn a_chosen_short_word_comes_first_the_next_time() {
    // 案 and 石 are matched to suffix entries, 紙で is cut differently from the
    // converter's 上|で: each used to be forgotten
    for (typed, want) in [("isi", "石"), ("kamide", "紙で"), ("kannji", "漢字"), ("ann", "案")] {
        let mut e = Engine::new(model());
        e.push_str(typed);
        let p = first_ja(&e);
        assert_ne!(p.text, want, "{typed} already gives {want}");
        let i = p.candidates.iter().position(|c| c == want).unwrap_or_else(|| panic!("{want} is not offered for {typed}: {:?}", p.candidates));
        assert!(e.select_candidate(0, i));
        e.commit();
        // right after itself, and at the start of a line
        e.push_str(typed);
        assert_eq!(first_ja(&e).text, want, "{typed} after {want}");
        e.clear();
        e.reset_context();
        e.push_str(typed);
        assert_eq!(first_ja(&e).text, want, "{typed}");
        // choosing the old first candidate again brings it back
        let old = p.text.clone();
        let i = first_ja(&e).candidates.iter().position(|c| *c == old).unwrap();
        assert!(e.select_candidate(0, i));
        e.commit();
        e.reset_context();
        e.push_str(typed);
        assert_eq!(first_ja(&e).text, old, "{typed} back to {old}");
    }
}

#[test]
fn the_engine_tells_a_line_the_user_changed_from_one_accepted_as_shown() {
    let mut e = Engine::new(model());
    e.push_str("isi");
    e.compose(true);
    assert!(!e.user_changed());
    assert!(e.next_candidate(0, 1));
    assert!(e.user_changed());
    e.commit();
    e.push_str("kore");
    assert!(!e.user_changed(), "a new composition starts unchanged");
    e.force_language(0, 4, Lang::En);
    assert!(e.user_changed());
}

#[test]
fn latex_commands_stay_and_the_words_around_them_convert() {
    // a command typed with no space before the words after it
    assert_eq!(convert(r"kokode\alphawoteigisuru"), r"ここで\alphaを定義する");
    assert_eq!(convert(r"\alphahateisuudearu"), r"\alphaは定数である");
    // the argument of a prose command is prose
    assert_eq!(convert(r"\section{hajimeni}"), r"\section{はじめに}");
    assert_eq!(convert(r"\textbf{juuyou}"), r"\textbf{重要}");
    assert_eq!(convert(r"\section{Introduction}"), r"\section{Introduction}");
    // mathematics and names are not
    assert_eq!(convert(r"denryuuha$I=\frac{V}{R}$demotomeru"), r"電流は$I=\frac{V}{R}$で求める");
    assert_eq!(convert(r"\cite{knuth1984}wosansyou"), r"\cite{knuth1984}を参照");
    assert_eq!(convert(r"\frac{a}{b}tonaru"), r"\frac{a}{b}となる");
    for s in [r"\sum_{i=1}^{n}x_i", r"\vec{F}=ma", r"P=VI\cos\theta", r"\label{eq:energy}", r"\begin{equation}", r"f=\frac{1}{2\pi\sqrt{LC}}", r"C:\Users\memo"] {
        assert_eq!(convert(s), s);
    }
    // `\$` is a dollar sign, not the start of mathematics
    assert_eq!(convert(r"denryuuha\$I=\frac{V}{R}$demotomeru"), r"電流は\$I=\frac{V}{R}$で求める");
    assert_eq!(convert(r"\%demotomeru"), r"\%で求める");
    // a command that is also a loanword is the command after a backslash
    assert_eq!(convert(r"kokode$\omega$ha"), r"ここで$\omega$は");
    // while the command is still being typed nothing is lost
    for n in 1..=r"kokode\alphawoteigisuru".len() {
        let typed = &r"kokode\alphawoteigisuru"[..n];
        let mut e = Engine::new(model());
        e.push_str(typed);
        let p = e.compose(false);
        assert!(!e.render(&p).is_empty(), "{typed}");
    }
    // a language forced on the line leaves the command as typed
    let mut e = Engine::new(model());
    e.push_str(r"kokode\omega ha");
    e.force_language(6, 12, Lang::Ja);
    let p = e.compose(true);
    assert!(e.render(&p).contains(r"\omega"), "{}", e.render(&p));
    e.toggle_last_language();
    let p = e.compose(true);
    assert!(e.render(&p).contains(r"\omega"), "{}", e.render(&p));
}

#[test]
fn a_verb_is_not_pushed_out_by_the_auxiliaries_of_its_reading() {
    // あげ has four entries of cost 0 (auxiliary, suffix) before the verb 上げ
    assert_eq!(convert("nedanwoagete"), "値段を上げて");
    assert_eq!(convert("ondowoagete"), "温度を上げて");
    assert_eq!(convert("ondowoagetehosii"), "温度を上げてほしい");
    assert_eq!(convert("main"), "main");
}

#[test]
fn a_capital_letter_alone_is_a_name_after_a_particle() {
    assert_eq!(convert("konozunoX"), "この図のX");
    assert_eq!(convert("XnoY"), "XのY");
    assert_eq!(convert("zuniX"), "図にX");
    assert_eq!(convert("konoX"), "このX");
    assert_eq!(convert("puranB"), "プランB");
}

#[test]
fn an_english_word_is_not_read_as_another_word_in_katakana() {
    // main is not マイン (mine) because a particle follows
    assert_eq!(convert("main"), "main");
    assert_eq!(convert("mainno"), "mainの");
    assert_eq!(convert("mainha"), "mainは");
    // words typed in romaji for their katakana stay katakana
    for (typed, kana) in [("pan", "パン"), ("pin", "ピン"), ("pen", "ペン"), ("panwotaberu", "パンを食べる"), ("hosuto", "ホスト")] {
        assert_eq!(convert(typed), kana);
    }
}
