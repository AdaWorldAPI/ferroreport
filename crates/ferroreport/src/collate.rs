//! The order texts sort in (`<sortField>`): as in a dictionary, not by character code.
//!
//! Texts are compared three times, each time only when the one before says they are the same:
//! their letters, whatever their case and accents; then their accents, spaces and hyphens; then
//! their case, small letters first. Signs go before digits and digits before letters, each kind
//! by code point. Accents are told from letters by Unicode's canonical decomposition. A few
//! languages have letters of their own in their alphabet ([`alphabet`]); the others follow the
//! general order.
//!
//! JasperReports orders texts with `java.text.Collator`. This gives the same order for what
//! names and codes are usually made of, but it is not that collator: among signs, and among
//! accents, and in languages with more letters of their own, the two can differ.
//!
//! @author Cristian Encarnacion

use unicode_normalization::char::{canonical_combining_class, compose};
use unicode_normalization::UnicodeNormalization;

/// The letters a language has besides those of the general order: each group goes right after a
/// letter, in this order.
fn alphabet(language: &str) -> &'static [(char, &'static str)] {
    match language {
        "es" => &[('n', "ñ")],
        "sv" | "fi" => &[('z', "åäö")],
        "da" | "nb" | "nn" | "no" => &[('z', "æøå")],
        _ => &[],
    }
}

/// What a text sorts by, compared field by field.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Default)]
pub(crate) struct Key {
    letters: Vec<Letter>,
    /// The accents, spaces and hyphens before the end of each letter, each letter's ended by
    /// [`END`].
    marks: Vec<u32>,
    capitals: Vec<bool>,
}

/// A sign, a digit or a letter, in that order; then the character it goes by, and its place
/// after it.
type Letter = (u8, char, usize);

const END: u32 = 0;
const SPACE: u32 = 1;
const HYPHEN: u32 = u32::MAX;

/// The order of texts in one language.
pub(crate) struct Collator {
    own: &'static [(char, &'static str)],
}

fn is_hyphen(c: char) -> bool {
    matches!(c, '-' | '\u{ad}' | '\u{2010}'..='\u{2015}' | '\u{2212}')
}

impl Collator {
    /// The order for a locale (`es-DO`, `es_DO`).
    pub fn new(locale: &str) -> Collator {
        let language = locale.split(['-', '_']).next().unwrap_or_default().to_ascii_lowercase();
        Collator { own: alphabet(&language) }
    }

    /// Where `letter` (a small one) goes when it is one of the language's own.
    fn own_letter(&self, letter: char) -> Option<Letter> {
        self.own.iter().find_map(|(after, letters)| Some((2, *after, letters.chars().position(|l| l == letter)? + 1)))
    }

    /// What `text` sorts by: made once, compared many times.
    pub fn key(&self, text: &str) -> Key {
        let mut key = Key::default();
        let mut chars = text.nfd().peekable();
        while let Some(c) = chars.next() {
            if c.is_whitespace() {
                key.marks.push(SPACE);
            } else if is_hyphen(c) {
                key.marks.push(HYPHEN);
            } else if canonical_combining_class(c) != 0 {
                key.marks.push(SPACE + c as u32);
            } else if c.is_control() {
                continue;
            } else {
                let capital = c.is_uppercase();
                // By way of the capital, so that ß goes as ss.
                for small in c.to_uppercase().flat_map(char::to_lowercase) {
                    let accented = chars.peek().and_then(|mark| compose(small, *mark));
                    let letter = match accented.and_then(|a| self.own_letter(a)) {
                        Some(own) => {
                            chars.next();
                            own
                        }
                        None => self.own_letter(small).unwrap_or_else(|| {
                            let kind = if small.is_alphabetic() { 2 } else { u8::from(small.is_numeric()) };
                            (kind, small, 0)
                        }),
                    };
                    key.letters.push(letter);
                    while let Some(mark) = chars.next_if(|m| canonical_combining_class(*m) != 0) {
                        key.marks.push(SPACE + mark as u32);
                    }
                    key.marks.push(END);
                    key.capitals.push(capital);
                }
            }
        }
        key
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `words`, given in the order they must sort in, put in it again from the last to the first.
    fn check(locale: &str, words: &str) {
        let collator = Collator::new(locale);
        let words: Vec<&str> = words.split(", ").collect();
        let mut sorted = words.clone();
        sorted.reverse();
        sorted.sort_by_cached_key(|w| collator.key(w));
        assert_eq!(sorted, words, "{locale}");
    }

    #[test]
    fn letters_then_accents_then_case() {
        check("en-US", "#5, (note), 10 mm, 2nd, apple, Apple, apricot, banana, cafe, café, cafés, Zoe, Zoë, Привет, 日本");
        check("es-DO", "Ana, Andrés, ángel, Ángela, José, Nadie, Nube, nuez, ñame, Ñandú, Óscar, oso, piña, pío");
        check("de-DE", "Apfel, Äpfel, Bär, Straßburg, Straße, Zug");
        check("sv-SE", "Anders, zebra, Åke, Älg, Örebro");
        check("da_DK", "Anders, zebra, Ærø, Østerbro, Århus");
        // Elsewhere those are letters with an accent.
        check("en", "Åke, Älg, Anders, Örebro, zebra");
        check("en", "nadie, ñame, Nube");
    }

    #[test]
    fn spaces_and_hyphens_count_after_the_letters() {
        check("en", "cool, coop, co op, co-op, co-ops");
        check("es", "San Antonio, SanJuan, San Juan, San-Juan, San Juan Bosco, Santiago");
        check("en", ", a, a b, ac");
    }

    /// The same letter written with its accent apart is the same letter.
    #[test]
    fn accents_apart_or_not() {
        let c = Collator::new("es");
        assert_eq!(c.key("n\u{303}ame\u{301}"), c.key("ñamé"));
        assert_eq!(c.key("STRASSE").letters, c.key("straße").letters);
    }
}
