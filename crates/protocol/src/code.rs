//! Room codes, and names that people typed.

use crate::{MAX_EMOTE, MAX_NAME};

/// Without letters and digits that look alike.
pub const CODE_LETTERS: &[u8; 31] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";
pub const CODE_LENGTH: usize = 6;

/// What somebody typed as a code: small letters, spaces and hyphens are fine.
pub fn read_code(typed: &str) -> Option<String> {
    let code: String = typed
        .chars()
        .take(40)
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| c.to_ascii_uppercase())
        .collect();
    let fits = code.len() == CODE_LENGTH && code.bytes().all(|b| CODE_LETTERS.contains(&b));
    fits.then_some(code)
}

/// A name or text that is safe to show: no control characters, and none that
/// turn the direction of writing or are invisible. `None` if nothing is left.
pub fn clean(typed: &str, longest: usize) -> Option<String> {
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'
                | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e007f}' | '\u{115f}' | '\u{1160}' | '\u{3164}' | '\u{ffa0}' | '\u{00ad}' | '\u{061c}' | '\u{180e}')
    };
    let mut out = String::new();
    let mut count = 0;
    let mut marks = 0;
    for c in typed.chars().filter(|c| !hidden(*c)) {
        let c = if c.is_whitespace() { ' ' } else { c };
        if c == ' ' && (out.is_empty() || out.ends_with(' ')) {
            continue;
        }
        // Piles of accents reach into the lines above and below.
        marks = if is_mark(c) { marks + 1 } else { 0 };
        if marks > 2 {
            continue;
        }
        if count == longest {
            break;
        }
        out.push(c);
        count += 1;
    }
    let out = out.trim_end();
    (!out.is_empty()).then(|| out.to_string())
}

fn is_mark(c: char) -> bool {
    matches!(c, '\u{0300}'..='\u{036f}' | '\u{0483}'..='\u{0489}' | '\u{1ab0}'..='\u{1aff}' | '\u{1dc0}'..='\u{1dff}'
        | '\u{20d0}'..='\u{20ff}' | '\u{fe00}'..='\u{fe2f}')
}

/// Whether this can be the name of an emote: small letters and `_`. Which ones there are is up to
/// the clients.
pub fn is_emote(name: &str) -> bool {
    (1..=MAX_EMOTE).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
}

pub fn clean_name(typed: &str) -> Option<String> {
    clean(typed, MAX_NAME)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_forgive_how_they_are_typed() {
        assert_eq!(read_code(" kxp-7qd "), Some("KXP7QD".into()));
        for wrong in ["", "KXP7Q", "KXP7QDD", "KXP7Q0", "../../", "KXP7QÄ"] {
            assert_eq!(read_code(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn emotes_are_plain_words() {
        assert!(is_emote("good_game") && is_emote(&"x".repeat(MAX_EMOTE)));
        for wrong in ["", "Nice", "nice!", "b ad", "é", "<b>", &"x".repeat(MAX_EMOTE + 1)] {
            assert!(!is_emote(wrong), "{wrong}");
        }
    }

    #[test]
    fn names_hold_nothing_odd() {
        assert_eq!(clean_name("  Ann \n  B\u{202e}ee "), Some("Ann Bee".into()));
        assert_eq!(clean_name("\u{200b}\u{7} "), None);
        assert_eq!(clean_name("Zoë 🐱"), Some("Zoë 🐱".into()));
        assert_eq!(clean_name(&"x".repeat(99)).unwrap().len(), MAX_NAME);
        assert_eq!(clean_name("a\u{301}\u{301}\u{301}\u{301}").unwrap().chars().count(), 3);
    }
}
