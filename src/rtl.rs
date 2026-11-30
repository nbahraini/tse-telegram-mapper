/// Minimal Arabic/Persian text support for egui, which has neither complex
/// shaping control nor a bidi algorithm: without this, Persian strings are
/// laid out left-to-right and appear reversed (as seen in the first builds).
///
/// `visual()` converts a logical-order string into a visual-order string:
/// 1. Arabic-script letters are replaced by their contextual presentation
///    forms (isolated / final / initial / medial), including lam-alef
///    ligatures — the classic "arabic reshaper" step.
/// 2. Each maximal run of Arabic-script characters (plus the spaces between
///    them) is reversed, so a left-to-right renderer displays it correctly
///    right-to-left. Latin text, digits and punctuation outside those runs
///    are left untouched.

struct Forms {
    ch: char,
    iso: char,
    fin: char,
    ini: char,
    med: char,
    joins_next: bool,
}

const fn f(ch: char, iso: char, fin: char, ini: char, med: char, joins_next: bool) -> Forms {
    Forms { ch, iso, fin, ini, med, joins_next }
}

const FORMS: &[Forms] = &[
    f('ء', '\u{FE80}', '\u{FE80}', '\u{FE80}', '\u{FE80}', false),
    f('آ', '\u{FE81}', '\u{FE82}', '\u{FE81}', '\u{FE82}', false),
    f('أ', '\u{FE83}', '\u{FE84}', '\u{FE83}', '\u{FE84}', false),
    f('ؤ', '\u{FE85}', '\u{FE86}', '\u{FE85}', '\u{FE86}', false),
    f('إ', '\u{FE87}', '\u{FE88}', '\u{FE87}', '\u{FE88}', false),
    f('ئ', '\u{FE89}', '\u{FE8A}', '\u{FE8B}', '\u{FE8C}', true),
    f('ا', '\u{FE8D}', '\u{FE8E}', '\u{FE8D}', '\u{FE8E}', false),
    f('ب', '\u{FE8F}', '\u{FE90}', '\u{FE91}', '\u{FE92}', true),
    f('ة', '\u{FE93}', '\u{FE94}', '\u{FE93}', '\u{FE94}', false),
    f('ت', '\u{FE95}', '\u{FE96}', '\u{FE97}', '\u{FE98}', true),
    f('ث', '\u{FE99}', '\u{FE9A}', '\u{FE9B}', '\u{FE9C}', true),
    f('ج', '\u{FE9D}', '\u{FE9E}', '\u{FE9F}', '\u{FEA0}', true),
    f('ح', '\u{FEA1}', '\u{FEA2}', '\u{FEA3}', '\u{FEA4}', true),
    f('خ', '\u{FEA5}', '\u{FEA6}', '\u{FEA7}', '\u{FEA8}', true),
    f('د', '\u{FEA9}', '\u{FEAA}', '\u{FEA9}', '\u{FEAA}', false),
    f('ذ', '\u{FEAB}', '\u{FEAC}', '\u{FEAB}', '\u{FEAC}', false),
    f('ر', '\u{FEAD}', '\u{FEAE}', '\u{FEAD}', '\u{FEAE}', false),
    f('ز', '\u{FEAF}', '\u{FEB0}', '\u{FEAF}', '\u{FEB0}', false),
    f('س', '\u{FEB1}', '\u{FEB2}', '\u{FEB3}', '\u{FEB4}', true),
    f('ش', '\u{FEB5}', '\u{FEB6}', '\u{FEB7}', '\u{FEB8}', true),
    f('ص', '\u{FEB9}', '\u{FEBA}', '\u{FEBB}', '\u{FEBC}', true),
    f('ض', '\u{FEBD}', '\u{FEBE}', '\u{FEBF}', '\u{FEC0}', true),
    f('ط', '\u{FEC1}', '\u{FEC2}', '\u{FEC3}', '\u{FEC4}', true),
    f('ظ', '\u{FEC5}', '\u{FEC6}', '\u{FEC7}', '\u{FEC8}', true),
    f('ع', '\u{FEC9}', '\u{FECA}', '\u{FECB}', '\u{FECC}', true),
    f('غ', '\u{FECD}', '\u{FECE}', '\u{FECF}', '\u{FED0}', true),
    f('ف', '\u{FED1}', '\u{FED2}', '\u{FED3}', '\u{FED4}', true),
    f('ق', '\u{FED5}', '\u{FED6}', '\u{FED7}', '\u{FED8}', true),
    f('ك', '\u{FED9}', '\u{FEDA}', '\u{FEDB}', '\u{FEDC}', true),
    f('ل', '\u{FEDD}', '\u{FEDE}', '\u{FEDF}', '\u{FEE0}', true),
    f('م', '\u{FEE1}', '\u{FEE2}', '\u{FEE3}', '\u{FEE4}', true),
    f('ن', '\u{FEE5}', '\u{FEE6}', '\u{FEE7}', '\u{FEE8}', true),
    f('ه', '\u{FEE9}', '\u{FEEA}', '\u{FEEB}', '\u{FEEC}', true),
    f('و', '\u{FEED}', '\u{FEEE}', '\u{FEED}', '\u{FEEE}', false),
    f('ى', '\u{FEEF}', '\u{FEF0}', '\u{FEEF}', '\u{FEF0}', false),
    f('ي', '\u{FEF1}', '\u{FEF2}', '\u{FEF3}', '\u{FEF4}', true),
    f('پ', '\u{FB56}', '\u{FB57}', '\u{FB58}', '\u{FB59}', true),
    f('چ', '\u{FB7A}', '\u{FB7B}', '\u{FB7C}', '\u{FB7D}', true),
    f('ژ', '\u{FB8A}', '\u{FB8B}', '\u{FB8A}', '\u{FB8B}', false),
    f('ک', '\u{FB8E}', '\u{FB8F}', '\u{FB90}', '\u{FB91}', true),
    f('گ', '\u{FB92}', '\u{FB93}', '\u{FB94}', '\u{FB95}', true),
    f('ی', '\u{FBFC}', '\u{FBFD}', '\u{FBFE}', '\u{FBFF}', true),
    f('ـ', '\u{0640}', '\u{0640}', '\u{0640}', '\u{0640}', true),
];

fn forms_of(c: char) -> Option<&'static Forms> {
    FORMS.iter().find(|t| t.ch == c)
}

/// Lam-alef ligature (isolated, final) for the alef variant following ل.
fn lam_alef(alef: char) -> Option<(char, char)> {
    match alef {
        'آ' => Some(('\u{FEF5}', '\u{FEF6}')),
        'أ' => Some(('\u{FEF7}', '\u{FEF8}')),
        'إ' => Some(('\u{FEF9}', '\u{FEFA}')),
        'ا' => Some(('\u{FEFB}', '\u{FEFC}')),
        _ => None,
    }
}

fn reshape(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out: Vec<char> = Vec::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let Some(cur) = forms_of(c) else {
            out.push(c);
            i += 1;
            continue;
        };
        // Previous letter joins into this one?
        let prev_joins = i > 0 && forms_of(chars[i - 1]).map(|p| p.joins_next).unwrap_or(false);
        // Lam-alef ligature
        if c == 'ل' && i + 1 < chars.len() {
            if let Some((iso, fin)) = lam_alef(chars[i + 1]) {
                out.push(if prev_joins { fin } else { iso });
                i += 2;
                continue;
            }
        }
        let next_joins = cur.joins_next
            && i + 1 < chars.len()
            && forms_of(chars[i + 1]).is_some();
        out.push(match (prev_joins, next_joins) {
            (true, true) => cur.med,
            (true, false) => cur.fin,
            (false, true) => cur.ini,
            (false, false) => cur.iso,
        });
        i += 1;
    }
    out.into_iter().collect()
}

fn is_rtl_char(c: char) -> bool {
    matches!(c, '\u{0600}'..='\u{06FF}' | '\u{FB50}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}')
}

/// True if the string contains any Arabic-script character.
pub fn has_arabic(s: &str) -> bool {
    s.chars().any(is_rtl_char)
}

/// Convert a logical-order (possibly mixed) string to visual order for
/// left-to-right renderers such as egui.
pub fn visual(input: &str) -> String {
    if !input.chars().any(is_rtl_char) {
        return input.to_string();
    }
    let shaped: Vec<char> = reshape(input).chars().collect();
    let mut out: Vec<char> = Vec::with_capacity(shaped.len());
    let mut i = 0;
    while i < shaped.len() {
        if is_rtl_char(shaped[i]) || shaped[i] == ' ' {
            // Collect a run of rtl chars and spaces.
            let start = i;
            let mut j = i;
            let mut last_rtl = i;
            while j < shaped.len() && (is_rtl_char(shaped[j]) || shaped[j] == ' ') {
                if is_rtl_char(shaped[j]) {
                    last_rtl = j;
                }
                j += 1;
            }
            // Leading spaces stay LTR-side.
            let mut k = start;
            while k <= last_rtl && shaped[k] == ' ' {
                out.push(' ');
                k += 1;
            }
            // Reverse the rtl core (letters + inner spaces).
            for m in (k..=last_rtl).rev() {
                out.push(shaped[m]);
            }
            // Trailing spaces of the run are emitted by the next iterations.
            i = last_rtl + 1;
        } else {
            out.push(shaped[i]);
            i += 1;
        }
    }
    out.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latin_unchanged() {
        assert_eq!(visual("Hello 123"), "Hello 123");
    }

    #[test]
    fn persian_word_reversed_and_shaped() {
        // خودرو logical -> visual: first char in visual order is the shaped
        // final form of و (U+FEEE area) and no base letters remain.
        let v = visual("خودرو");
        assert!(!v.contains('خ'));
        assert_eq!(v.chars().count(), 5);
    }

    #[test]
    fn mixed_keeps_latin_runs() {
        let v = visual("Loaded خودرو — 200 bars");
        assert!(v.starts_with("Loaded "));
        assert!(v.ends_with(" — 200 bars"));
    }
}
