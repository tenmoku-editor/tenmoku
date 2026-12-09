//! Lorem ipsum text for `lorem`, `loremN`, `loremN-M` and `lipsum`, from
//! Emmet's Latin vocabulary, made as Emmet makes it (sentences of 2 to 30
//! words, a few commas, the first sentence "Lorem ipsum dolor sit amet…")
//! but from a fixed seed, so an expansion is the same text every time:
//! tests and undo stay deterministic.

use crate::{Error, MAX_OUTPUT, data};

/// Words an element named `name` asks for, if it's lorem ipsum: `lorem` is
/// 30, `lorem5` 5, `lorem5-10` 5 to 10.
pub(crate) fn words(name: &str) -> Option<(usize, usize)> {
    let lower = name.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("lorem")
        .or_else(|| lower.strip_prefix("lipsum"))?;
    let (min, max) = match rest.split_once('-') {
        Some((min, max)) => (min, Some(max)),
        None => (rest, None),
    };
    let number = |digits: &str| -> Option<Option<usize>> {
        if digits.is_empty() {
            return Some(None);
        }
        if !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        Some(Some(digits.bytes().fold(0usize, |n, d| {
            n.saturating_mul(10).saturating_add(usize::from(d - b'0'))
        })))
    };
    let min = number(min)?.map_or(30, |n| n.max(1));
    let max = match max {
        Some(max) => number(max)?.map_or(min, |n| n.max(min)),
        None => min,
    };
    Some((min, max))
}

/// A source of lorem ipsum; one per expansion.
pub(crate) struct Lorem {
    state: u64,
}

impl Lorem {
    pub(crate) fn new() -> Lorem {
        Lorem {
            state: 0x9E37_79B9_7F4A_7C15,
        }
    }

    /// xorshift64*: a number in `from..to`, or `from` if that's empty.
    fn rand(&mut self, from: usize, to: usize) -> usize {
        if to <= from {
            return from;
        }
        self.state ^= self.state >> 12;
        self.state ^= self.state << 25;
        self.state ^= self.state >> 27;
        let n = self.state.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32;
        from + (n as usize) % (to - from)
    }

    /// A paragraph of `min..=max` words, opening with the common sentence
    /// if `common`; [`Error::TooLarge`] once `budget` bytes run out.
    pub(crate) fn paragraph(
        &mut self,
        (min, max): (usize, usize),
        common: bool,
        budget: &mut usize,
    ) -> Result<String, Error> {
        if min > MAX_OUTPUT {
            return Err(Error::TooLarge);
        }
        let vocabulary = data::lorem();
        let count = self.rand(min, max.min(MAX_OUTPUT).saturating_add(1));
        let mut out = String::new();
        let mut total = 0;
        if common && !vocabulary.common.is_empty() {
            let words: Vec<&str> = vocabulary.common.iter().take(count).copied().collect();
            total += words.len();
            self.sentence(&mut out, words, '.', budget)?;
        }
        while total < count && !vocabulary.words.is_empty() {
            let n = self.rand(2, 30).min(count - total);
            let words = self.sample(&vocabulary.words, n);
            total += words.len();
            let end = ['?', '!', '.', '.'][self.rand(0, 4)];
            self.sentence(&mut out, words, end, budget)?;
        }
        Ok(out)
    }

    /// `count` different words of `words`.
    fn sample(&mut self, words: &[&'static str], count: usize) -> Vec<&'static str> {
        let count = count.min(words.len());
        let mut out: Vec<&'static str> = Vec::with_capacity(count);
        while out.len() < count {
            let word = words[self.rand(0, words.len())];
            if !out.contains(&word) {
                out.push(word);
            }
        }
        out
    }

    fn sentence(
        &mut self,
        out: &mut String,
        words: Vec<&str>,
        end: char,
        budget: &mut usize,
    ) -> Result<(), Error> {
        let words = self.commas(words);
        let start = out.len();
        if start > 0 {
            out.push(' ');
        }
        for (i, word) in words.iter().enumerate() {
            if i > 0 {
                out.push(' ');
            }
            if i == 0 {
                let mut chars = word.chars();
                out.extend(chars.next().map(|c| c.to_ascii_uppercase()));
                out.push_str(chars.as_str());
            } else {
                out.push_str(word);
            }
        }
        out.push(end);
        let added = out.len() - start;
        *budget = budget.checked_sub(added).ok_or(Error::TooLarge)?;
        Ok(())
    }

    /// `words` with a comma after a few, as Emmet places them.
    fn commas(&mut self, words: Vec<&str>) -> Vec<String> {
        let mut words: Vec<String> = words.into_iter().map(str::to_string).collect();
        let len = words.len();
        if len < 2 {
            return words;
        }
        let commas = match len {
            0..=3 => 0,
            4..=6 => self.rand(0, 1),
            7..=12 => self.rand(0, 2),
            _ => self.rand(1, 4),
        };
        for _ in 0..commas {
            let at = self.rand(0, len - 2);
            if !words[at].ends_with(',') {
                words[at].push(',');
            }
        }
        words
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_reads_the_counts() {
        assert_eq!(words("lorem"), Some((30, 30)));
        assert_eq!(words("lorem5"), Some((5, 5)));
        assert_eq!(words("Lipsum5-10"), Some((5, 10)));
        assert_eq!(words("lorem10-3"), Some((10, 10)));
        assert_eq!(words("lorem0"), Some((1, 1)));
        assert_eq!(words("loremx"), None);
        assert_eq!(words("div"), None);
    }

    #[test]
    fn paragraphs_are_the_same_every_time() {
        let mut budget = MAX_OUTPUT;
        let a = Lorem::new().paragraph((30, 30), true, &mut budget).unwrap();
        let b = Lorem::new().paragraph((30, 30), true, &mut budget).unwrap();
        assert_eq!(a, b);
        assert!(a.starts_with("Lorem"), "{a}");
        assert_eq!(a.split_whitespace().count(), 30);
    }

    #[test]
    fn a_huge_count_runs_out_of_budget() {
        let mut budget = MAX_OUTPUT;
        let result = Lorem::new().paragraph((MAX_OUTPUT, MAX_OUTPUT), true, &mut budget);
        assert_eq!(result, Err(Error::TooLarge));
    }
}
