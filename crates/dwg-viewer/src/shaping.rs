//! Text that needs more than left-to-right glyph placement.
//!
//! The renderer places glyphs one after another, so right-to-left scripts
//! have to be prepared: Arabic letters are replaced by their joined
//! presentation forms (initial, medial, final), and each line is put into
//! visual order. What comes out is a string that, drawn left to right,
//! looks right.

use unicode_bidi::BidiInfo;

/// Whether the text has anything that needs the treatment (the Hebrew and
/// Arabic blocks, and the presentation forms).
fn needs_shaping(s: &str) -> bool {
    s.chars().any(|c| {
        matches!(c as u32,
            0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF | 0x200F | 0x202B | 0x202E | 0x2067)
    })
}

fn is_arabic(c: char) -> bool {
    matches!(c as u32, 0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF)
}

fn mirror(c: char) -> char {
    match c {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        '<' => '>',
        '>' => '<',
        '«' => '»',
        '»' => '«',
        c => c,
    }
}

/// One line, logical order in, visual order out.
fn visual_line(line: &str) -> String {
    let shaped = if line.chars().any(is_arabic) {
        ar_reshaper::reshape_line(line)
    } else {
        line.to_string()
    };
    let info = BidiInfo::new(&shaped, None);
    let mut out = String::with_capacity(shaped.len());
    for para in &info.paragraphs {
        let (levels, runs) = info.visual_runs(para, para.range.clone());
        for run in runs {
            let text = &shaped[run.clone()];
            if levels[run.start].is_rtl() {
                out.extend(text.chars().rev().map(mirror));
            } else {
                out.push_str(text);
            }
        }
    }
    out
}

/// The text as it should be drawn left to right. Text without right-to-left
/// scripts is returned as it is.
pub fn to_visual(text: &str) -> String {
    if !needs_shaping(text) {
        return text.to_string();
    }
    text.split('\n')
        .map(visual_line)
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latin_is_untouched() {
        assert_eq!(to_visual("Wall (A) 12"), "Wall (A) 12");
        assert_eq!(to_visual("Слой 1\nΑβγ"), "Слой 1\nΑβγ");
    }

    #[test]
    fn arabic_is_joined_and_reversed() {
        // "سلم": seen, lam and meem all join, so they become presentation
        // forms.
        let v = to_visual("سلم");
        assert_eq!(v.chars().count(), 3, "{v:?}");
        assert!(
            v.chars().all(|c| matches!(c as u32, 0xFE70..=0xFEFF)),
            "{v:?}"
        );
        // Visual order: the last letter (meem, final form) comes first, the
        // first letter (seen, initial form) last.
        assert_eq!(v.chars().next(), Some('\u{FEE2}'), "{v:?}");
        assert_eq!(v.chars().last(), Some('\u{FEB3}'), "{v:?}");
        // "سلام" has lam+alef, which is one ligature glyph.
        assert_eq!(to_visual("سلام").chars().count(), 3);
    }

    #[test]
    fn lam_alef_ligature_and_numbers() {
        let v = to_visual("لا");
        assert_eq!(v.chars().count(), 1, "{v:?}");
        // Digits keep their order inside right-to-left text.
        let v = to_visual("ا 123");
        assert!(v.contains("123"), "{v:?}");
    }

    #[test]
    fn hebrew_is_reversed_and_brackets_mirror() {
        let v = to_visual("אבג");
        assert_eq!(v, "גבא");
        assert_eq!(to_visual("(אב)"), "(בא)");
    }

    #[test]
    fn mixed_runs_keep_latin_in_place() {
        // Latin first: paragraph is left to right, the Hebrew run reversed.
        assert_eq!(to_visual("ab אב cd"), "ab בא cd");
    }
}
