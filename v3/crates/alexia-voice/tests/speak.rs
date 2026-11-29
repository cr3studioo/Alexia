// SPDX-License-Identifier: AGPL-3.0-only
//! P6-05: a reply cut into sentences while it is written, and markdown as words to say.

use alexia_voice::speak::{speakable, Next, Sentences, SENTENCE_MAX};

fn say(v: &[&str]) -> Next {
    Next::Say(v.iter().map(|s| s.to_string()).collect())
}

#[test]
fn first_sentence_before_the_rest() {
    let mut s = Sentences::new();
    assert_eq!(s.draft("Sure"), say(&[]));
    assert_eq!(s.draft("Sure. The"), say(&["Sure."]));
    assert_eq!(s.draft("Sure. The meeting is at 3."), say(&[]));
    assert_eq!(
        s.finish("Sure. The meeting is at 3."),
        say(&["The meeting is at 3."])
    );
}

#[test]
fn decimals_and_abbreviations_do_not_split() {
    let mut s = Sentences::new();
    assert_eq!(
        s.draft("It costs 3.5 € e.g. today. Ok. "),
        say(&["It costs 3.5 € e.g. today.", "Ok."])
    );
    let mut s = Sentences::new();
    assert_eq!(
        s.draft("Ask Dr. Novak, i.e. her, or J. Smith. Then go. "),
        say(&["Ask Dr. Novak, i.e. her, or J. Smith.", "Then go."])
    );
}

#[test]
fn czech_abbreviations() {
    let mut s = Sentences::new();
    assert_eq!(
        s.draft("Přijdu např. v pět. Dobře. "),
        say(&["Přijdu např. v pět.", "Dobře."])
    );
    let mut s = Sentences::new();
    assert_eq!(
        s.draft("Mám pivo, víno atd. a chleba, tj. vše. Hotovo! "),
        say(&["Mám pivo, víno atd. a chleba, tj. vše.", "Hotovo!"])
    );
}

#[test]
fn restart_is_noticed() {
    let mut s = Sentences::new();
    assert_eq!(
        s.draft("Hello there. How are you? "),
        say(&["Hello there.", "How are you?"])
    );
    assert_eq!(
        s.draft("Howdy. Fine, thanks. "),
        Next::Restarted(vec!["Howdy.".to_string(), "Fine, thanks.".to_string()])
    );
    // After the restart it carries on from the new text.
    assert_eq!(
        s.draft("Howdy. Fine, thanks. And you? "),
        say(&["And you?"])
    );
}

#[test]
fn code_is_not_read() {
    assert_eq!(speakable("Run `cargo test` now."), "Run now.");
    let spoken = speakable("Try this:\n```rust\nlet secret = 1;\n```\nDone.");
    assert!(!spoken.contains("secret"), "{spoken}");
    assert_eq!(spoken.matches("(the code is in the chat)").count(), 1);
    assert!(spoken.starts_with("Try this:") && spoken.ends_with("Done."));
    // A full stop inside a code fence does not end a sentence.
    let mut s = Sentences::new();
    assert_eq!(
        s.draft("Try:\n```\nx. y. z. \n```\nOk. "),
        say(&["Try: (the code is in the chat)", "Ok."])
    );
}

#[test]
fn links_read_as_text() {
    assert_eq!(
        speakable("See [the docs](https://example.com/docs) and ![a cat](cat.png) <b>now</b>."),
        "See the docs and now."
    );
}

#[test]
fn bare_url_is_a_link() {
    assert_eq!(
        speakable("Open https://example.com/a?b=1, then www.example.org."),
        "Open a link, then a link."
    );
}

#[test]
fn lists_and_headings() {
    let md = "# Plan\n\n- **first** thing\n* second_thing\n1. third\n> quoted ~~old~~ words\n| a | b |\n|---|---|\n| 1 | 2 |";
    assert_eq!(
        speakable(md),
        "Plan first thing secondthing third quoted old words a, b 1, 2"
    );
}

#[test]
fn long_sentence_is_cut_at_a_comma() {
    let text = format!("{}end. Next", "aaaa bbbb, ".repeat(40));
    let mut s = Sentences::new();
    let Next::Say(v) = s.draft(&text) else {
        panic!("not a restart");
    };
    assert!(v.len() >= 2, "{v:?}");
    assert!(v.iter().all(|p| p.chars().count() <= SENTENCE_MAX), "{v:?}");
    assert!(v[0].ends_with(','), "{:?}", v[0]);
    assert!(v.last().unwrap().ends_with("end."));
}

#[test]
fn finish_with_nothing_left_is_empty() {
    let mut s = Sentences::new();
    assert_eq!(s.draft("All done. "), say(&["All done."]));
    assert_eq!(s.finish("All done. "), say(&[]));
    let mut s = Sentences::new();
    assert_eq!(s.finish(""), say(&[]));
}
