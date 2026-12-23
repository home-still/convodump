//! One text timed by another: the listener's words take the times of the engine's.
//!
//! Both heard the same few seconds, so their words are aligned by edit distance. A word both heard is
//! marked, and takes the engine's time; the words between two such anchors share the time between them
//! in proportion to their length.

use crate::engine::EngineWord;

/// A word of a run, its time, and whether both recognizers heard it (`None` with one recognizer).
#[derive(Debug, Clone, PartialEq)]
pub struct Heard {
    pub text: String,
    pub start_s: f64,
    pub end_s: f64,
    pub agreed: Option<bool>,
}

/// The letters and digits of a word: what two recognizers can agree on, whatever their punctuation.
fn bare(word: &str) -> String {
    word.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// The engine's own words, when nothing else listened, each with a time inside `[from_s, to_s]`: a turn
/// is heard with a little of what stands around it.
pub fn alone(words: &[EngineWord], from_s: f64, to_s: f64) -> Vec<Heard> {
    let mut free_from = from_s;
    words
        .iter()
        .map(|w| {
            let start_s = w.start.clamp(free_from, to_s.max(free_from));
            free_from = w.end.clamp(start_s, to_s.max(start_s));
            Heard {
                text: w.word.clone(),
                start_s,
                end_s: free_from,
                agreed: None,
            }
        })
        .collect()
}

/// `text` in words, each with a time inside `[from_s, to_s]`.
pub fn timed(text: &str, engine: &[EngineWord], from_s: f64, to_s: f64) -> Vec<Heard> {
    let said: Vec<&str> = text.split_whitespace().collect();
    let ours: Vec<String> = said.iter().map(|w| bare(w)).collect();
    let theirs: Vec<String> = engine.iter().map(|w| bare(&w.word)).collect();
    let partner = partners(&ours, &theirs);

    let mut words: Vec<Heard> = Vec::with_capacity(said.len());
    let mut waiting: Vec<usize> = Vec::new();
    let mut free_from = from_s;
    for (i, word) in said.iter().enumerate() {
        words.push(Heard {
            text: (*word).to_owned(),
            start_s: free_from,
            end_s: free_from,
            agreed: Some(partner[i].is_some_and(|j| ours[i] == theirs[j])),
        });
        match partner[i] {
            Some(j) => {
                let start_s = engine[j].start.clamp(free_from, to_s.max(free_from));
                share(&mut words, &waiting, free_from, start_s);
                waiting.clear();
                words[i].start_s = start_s;
                words[i].end_s = engine[j].end.clamp(start_s, to_s.max(start_s));
                free_from = words[i].end_s;
            }
            None => waiting.push(i),
        }
    }
    share(&mut words, &waiting, free_from, to_s.max(free_from));
    words
}

/// Spreads the waiting words over `[from_s, to_s]`, each as long as its letters.
fn share(words: &mut [Heard], waiting: &[usize], from_s: f64, to_s: f64) {
    let letters: usize = waiting.iter().map(|&i| words[i].text.chars().count()).sum();
    if letters == 0 {
        return;
    }
    let each = (to_s - from_s).max(0.0) / letters as f64;
    let mut at = from_s;
    for &i in waiting {
        words[i].start_s = at;
        at += each * words[i].text.chars().count() as f64;
        words[i].end_s = at;
    }
}

/// For each of our words the engine's word it stands beside in the cheapest alignment, if any.
fn partners(ours: &[String], theirs: &[String]) -> Vec<Option<usize>> {
    let (n, m) = (ours.len(), theirs.len());
    let wide = m + 1;
    let mut cost = vec![0u32; (n + 1) * wide];
    for (j, first) in cost.iter_mut().take(wide).enumerate() {
        *first = j as u32;
    }
    for i in 1..=n {
        cost[i * wide] = i as u32;
        for j in 1..=m {
            let beside = cost[(i - 1) * wide + j - 1] + u32::from(ours[i - 1] != theirs[j - 1]);
            let without = cost[(i - 1) * wide + j].min(cost[i * wide + j - 1]) + 1;
            cost[i * wide + j] = beside.min(without);
        }
    }
    let mut found = vec![None; n];
    let (mut i, mut j) = (n, m);
    while i > 0 && j > 0 {
        let here = cost[i * wide + j];
        if here == cost[(i - 1) * wide + j - 1] + u32::from(ours[i - 1] != theirs[j - 1]) {
            found[i - 1] = Some(j - 1);
            i -= 1;
            j -= 1;
        } else if here == cost[(i - 1) * wide + j] + 1 {
            i -= 1;
        } else {
            j -= 1;
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine(words: &[(&str, f64, f64)]) -> Vec<EngineWord> {
        words
            .iter()
            .map(|(word, start, end)| EngineWord {
                word: (*word).to_owned(),
                start: *start,
                end: *end,
                confidence: None,
                speaker: None,
            })
            .collect()
    }

    #[test]
    fn a_word_both_heard_takes_the_engines_time_and_is_marked() {
        let heard = timed(
            "Please leave.",
            &engine(&[("please", 1.0, 1.4), ("leave", 1.5, 1.9)]),
            0.9,
            2.0,
        );
        assert_eq!(
            heard
                .iter()
                .map(|w| (w.text.as_str(), w.start_s, w.end_s, w.agreed))
                .collect::<Vec<_>>(),
            vec![
                ("Please", 1.0, 1.4, Some(true)),
                ("leave.", 1.5, 1.9, Some(true))
            ]
        );
    }

    #[test]
    fn a_word_only_the_listener_heard_stands_between_its_neighbours() {
        let heard = timed(
            "We are closed now.",
            &engine(&[("we", 1.0, 1.2), ("now", 2.0, 2.4)]),
            0.0,
            3.0,
        );
        assert_eq!(
            heard.iter().map(|w| w.agreed.unwrap()).collect::<Vec<_>>(),
            vec![true, false, false, true]
        );
        // "are" (3 letters) and "closed" (6) share 1.2 to 2.0.
        assert!((heard[1].start_s - 1.2).abs() < 1e-9);
        assert!((heard[1].end_s - (1.2 + 0.8 / 3.0)).abs() < 1e-9);
        assert!((heard[2].end_s - 2.0).abs() < 1e-9);
    }

    #[test]
    fn times_never_run_backwards_or_out_of_the_run() {
        let heard = timed(
            "one two three four",
            &engine(&[("one", 5.0, 9.0), ("four", 4.0, 4.5)]),
            4.0,
            6.0,
        );
        let mut before = 4.0;
        for word in &heard {
            assert!(
                word.start_s >= before && word.end_s >= word.start_s && word.end_s <= 6.0,
                "{word:?}"
            );
            before = word.end_s;
        }
    }

    #[test]
    fn the_engines_own_words_stay_in_their_turn() {
        let heard = alone(
            &engine(&[("so", 0.9, 1.2), ("I", 1.1, 1.3), ("said", 1.9, 2.1)]),
            1.0,
            2.0,
        );
        assert_eq!(
            heard
                .iter()
                .map(|w| (w.text.as_str(), w.start_s, w.end_s, w.agreed))
                .collect::<Vec<_>>(),
            vec![
                ("so", 1.0, 1.2, None),
                ("I", 1.2, 1.3, None),
                ("said", 1.9, 2.0, None)
            ]
        );
    }

    #[test]
    fn a_misheard_word_keeps_its_place_and_is_not_marked() {
        let heard = timed(
            "flip sides",
            &engine(&[("flip", 1.0, 1.2), ("size", 1.2, 1.6)]),
            0.0,
            2.0,
        );
        assert_eq!(
            (heard[1].start_s, heard[1].end_s, heard[1].agreed),
            (1.2, 1.6, Some(false))
        );
    }

    #[test]
    fn nothing_heard_is_no_words() {
        assert!(timed("", &engine(&[("mm", 0.1, 0.2)]), 0.0, 1.0).is_empty());
        let only = timed("Mm.", &[], 1.0, 2.0);
        assert_eq!((only[0].start_s, only[0].end_s), (1.0, 2.0));
        assert_eq!(only[0].agreed, Some(false));
    }
}
