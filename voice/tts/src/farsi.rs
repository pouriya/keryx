//! Farsi normalization and sentence-chunk planning for Cilla Lite.
//!
//! This is a direct port of `models/cilla-lite/normalize_fa.py` and the text/audio
//! planning helpers in `models/cilla-lite/speak_fa.py`. In particular, the order
//! of the normalization passes is significant.

use regex::{Captures, Regex};
use std::fmt::Write as _;
use std::sync::LazyLock;
use unicode_normalization::UnicodeNormalization;

pub const PAUSE_SAMPLES: usize = 3_600; // 150 ms at the bundled model's 24 kHz rate.
pub const MAX_SPLIT_DEPTH: usize = 2;
pub const CAP_RATIO: f32 = 0.97;

const ZWNJ: char = '\u{200c}';
const MAX_NUMBER_DIGITS: usize = 12;
const PERSIAN_LETTERS: &str = "آابپتثجچحخدذرزژسشصضطظعغفقکگلمنوهیئ";
const KEPT_PUNCT: &str = ".،؛؟!:";
const BREAK_CHARS: &[char] = &['.', '!', '؟', '،', '؛', ':'];
const EZAFE_MARK: char = '\0';

const ONES: &[&str] = &[
    "", "یک", "دو", "سه", "چهار", "پنج", "شش", "هفت", "هشت", "نه",
];
const TEENS: &[&str] = &[
    "ده",
    "یازده",
    "دوازده",
    "سیزده",
    "چهارده",
    "پانزده",
    "شانزده",
    "هفده",
    "هجده",
    "نوزده",
];
const TENS: &[&str] = &[
    "",
    "",
    "بیست",
    "سی",
    "چهل",
    "پنجاه",
    "شصت",
    "هفتاد",
    "هشتاد",
    "نود",
];
const HUNDREDS: &[&str] = &[
    "",
    "صد",
    "دویست",
    "سیصد",
    "چهارصد",
    "پانصد",
    "ششصد",
    "هفتصد",
    "هشتصد",
    "نهصد",
];
const SCALES: &[(u128, &str)] = &[
    (1_000_000_000_000, "تریلیون"),
    (1_000_000_000, "میلیارد"),
    (1_000_000, "میلیون"),
    (1_000, "هزار"),
];
const JOIN: &str = " و ";

static DIACRITICS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[\u{064B}-\u{0655}\u{0670}\u{06D6}-\u{06ED}\u{0656}-\u{065F}]").unwrap()
});
static INVISIBLES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"[\u{200B}\u{200D}\u{200E}\u{200F}\u{202A}-\u{202E}\u{2066}-\u{2069}\u{FEFF}\u{00AD}]",
    )
    .unwrap()
});
static NUMBER_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d+)(?:[.](\d+))?").unwrap());
static PERCENT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[٪%]").unwrap());
static ZWNJ_RUN_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"‌+").unwrap());
static ZWNJ_SPACE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*‌\s*").unwrap());
static SPACE_BEFORE_PUNCT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s+([.،؛؟!:])").unwrap());
static WHITESPACE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());

/// Add the sentence terminator expected by the model, unless one is present.
#[must_use]
pub fn with_end(text: &str) -> String {
    let text = python_trim(text);
    // Python's `text[-1:] in ".؟!"` is also true for an empty slice.
    if text.is_empty()
        || text
            .chars()
            .next_back()
            .is_some_and(|c| matches!(c, '.' | '؟' | '!'))
    {
        text.to_owned()
    } else {
        format!("{text}.")
    }
}

fn under_thousand(mut n: u128) -> String {
    let mut parts = Vec::new();
    if n >= 100 {
        // Indexing deliberately retains the reference's valid domain: a scale
        // count over 999 is an error there too.
        parts.push(HUNDREDS[(n / 100) as usize]);
        n %= 100;
    }
    if n >= 20 {
        parts.push(TENS[(n / 10) as usize]);
        n %= 10;
    }
    if (10..20).contains(&n) {
        parts.push(TEENS[(n - 10) as usize]);
        n = 0;
    }
    if n > 0 {
        parts.push(ONES[n as usize]);
    }
    parts.join(JOIN)
}

/// Read a non-negative integer as Persian words.
///
/// Like the Python reference, values from `10^15` upwards are outside the
/// supported scale-count domain and panic rather than producing a new reading.
///
/// # Panics
///
/// Panics when a scale count exceeds 999 (at `10^15` and above), matching the
/// Python implementation's out-of-range list indexing.
#[must_use]
pub fn number_to_words(mut n: u128) -> String {
    if n == 0 {
        return "صفر".to_owned();
    }
    let mut parts = Vec::new();
    for &(value, name) in SCALES {
        if n >= value {
            let count = n / value;
            n %= value;
            // "هزار", not "یک هزار", but "یک میلیون".
            let head = if count == 1 && value == 1_000 {
                String::new()
            } else {
                format!("{} ", under_thousand(count))
            };
            parts.push(format!("{head}{name}").trim().to_owned());
        }
    }
    if n > 0 {
        parts.push(under_thousand(n));
    }
    parts.join(JOIN)
}

// Python's `\d` and `int()` accept every Unicode decimal digit, not just ASCII.
// Each entry is the zero of a ten-codepoint Nd block (Unicode 15, as used by
// the reference). Persian and Arabic-Indic digits have already become ASCII
// before this helper is normally needed, but public normalization should retain
// Python's behavior for other digit scripts too.
const DECIMAL_ZEROES: &[u32] = &[
    0x0030, 0x0660, 0x06F0, 0x07C0, 0x0966, 0x09E6, 0x0A66, 0x0AE6, 0x0B66, 0x0BE6, 0x0C66, 0x0CE6,
    0x0D66, 0x0DE6, 0x0E50, 0x0ED0, 0x0F20, 0x1040, 0x1090, 0x17E0, 0x1810, 0x1946, 0x19D0, 0x1A80,
    0x1A90, 0x1B50, 0x1BB0, 0x1C40, 0x1C50, 0xA620, 0xA8D0, 0xA900, 0xA9D0, 0xA9F0, 0xAA50, 0xABF0,
    0xFF10, 0x104A0, 0x10D30, 0x11066, 0x110F0, 0x11136, 0x111D0, 0x112F0, 0x11450, 0x114D0,
    0x11650, 0x116C0, 0x11730, 0x118E0, 0x11950, 0x11C50, 0x11D50, 0x11DA0, 0x11F50, 0x16A60,
    0x16AC0, 0x16B50, 0x1D7CE, 0x1D7D8, 0x1D7E2, 0x1D7EC, 0x1D7F6, 0x1E140, 0x1E2F0, 0x1E4F0,
    0x1E950, 0x1FBF0,
];

fn decimal_value(c: char) -> Option<u32> {
    let value = c as u32;
    DECIMAL_ZEROES
        .iter()
        .find_map(|&zero| value.checked_sub(zero).filter(|offset| *offset < 10))
}

fn digits_to_u128(digits: &str) -> u128 {
    digits.chars().fold(0, |value, digit| {
        value * 10 + u128::from(decimal_value(digit).expect("NUMBER_RE matched a non-digit"))
    })
}

fn digits_one_by_one(digits: &str) -> String {
    digits
        .chars()
        .map(|digit| {
            let value = decimal_value(digit).expect("NUMBER_RE matched a non-digit") as usize;
            if value == 0 { "صفر" } else { ONES[value] }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn number_token_to_words(captures: &Captures<'_>) -> String {
    let whole = captures.get(1).unwrap().as_str();
    let fraction = captures.get(2).map(|m| m.as_str());
    // These are Unicode scalar counts, matching Python len(), not UTF-8 bytes.
    if whole.chars().count() > MAX_NUMBER_DIGITS
        || (whole.starts_with('0') && whole.chars().count() > 1)
    {
        let mut out = format!(" {} ", digits_one_by_one(whole));
        if let Some(fraction) = fraction {
            out = format!(" {} {}", out.trim_end(), digits_one_by_one(fraction));
            out.push(' ');
        }
        return out;
    }

    let stripped = whole.trim_start_matches('0');
    let whole = if stripped.is_empty() { "0" } else { stripped };
    let mut words = number_to_words(digits_to_u128(whole));
    if let Some(fraction) = fraction {
        let fraction = fraction.trim_end_matches('0');
        if fraction.is_empty() {
            return format!(" {words} ");
        }
        let unit = match fraction.chars().count() {
            1 => Some("دهم"),
            2 => Some("صدم"),
            3 => Some("هزارم"),
            _ => None,
        };
        if let Some(unit) = unit {
            write!(
                words,
                " ممیز {} {unit}",
                number_to_words(digits_to_u128(fraction))
            )
            .unwrap();
        } else {
            write!(words, " ممیز {}", digits_one_by_one(fraction)).unwrap();
        }
    }
    format!(" {words} ")
}

fn is_word_char(c: char) -> bool {
    // Python re's Unicode `\w`: alphanumerics plus underscore.
    c == '_' || c.is_alphanumeric()
}

fn strip_thousands_commas(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    for (i, &c) in chars.iter().enumerate() {
        let remove = c == ','
            && i > 0
            && decimal_value(chars[i - 1]).is_some()
            && i + 3 < chars.len()
            && chars[i + 1..=i + 3]
                .iter()
                .all(|&c| decimal_value(c).is_some())
            && (i + 4 == chars.len() || !is_word_char(chars[i + 4]));
        if !remove {
            out.push(c);
        }
    }
    out
}

fn numbers_to_words(text: &str) -> String {
    // Python: (?<=\d),(?=\d\d\d\b). A manual scan supplies both lookarounds.
    let text = strip_thousands_commas(text);
    NUMBER_RE
        .replace_all(&text, |captures: &Captures<'_>| {
            number_token_to_words(captures)
        })
        .into_owned()
}

fn fold_char(c: char) -> Option<&'static str> {
    Some(match c {
        'ي' | 'ى' | 'ۍ' | 'ې' => "ی",
        'ك' | 'ڪ' => "ک",
        'ة' | 'ۀ' | 'ۂ' | 'ۃ' => "ه",
        'أ' | 'إ' | 'ٱ' | 'ٲ' | 'ٳ' => "ا",
        'ؤ' => "و",
        'ء' | 'ـ' => "",
        _ => return None,
    })
}

fn fold_digit(c: char) -> char {
    let value = c as u32;
    if (0x06F0..0x06FA).contains(&value) || (0x0660..0x066A).contains(&value) {
        char::from_u32(u32::from(b'0') + (value & 0xF)).unwrap()
    } else {
        c
    }
}

fn map_punctuation(c: char) -> Option<&'static str> {
    Some(match c {
        // The identity mappings are included alongside their ASCII sources;
        // translate() applies all of these in the same Python pass.
        ',' | '،' => "،",
        '?' | '؟' => "؟",
        ';' | '؛' => "؛",
        '٬' => "",
        '٫' | '…' => ".",
        '»' | '«' | '“' | '”' | '‘' | '’' | '"' | '\'' | '`' | '(' | ')' | '[' | ']' | '{'
        | '}' | '–' | '—' | '−' | '-' | '‐' | '/' | '\\' | '*' | '_' | '|' | '×' | '=' | '+' => {
            " "
        }
        _ => return None,
    })
}

fn is_allowed(c: char) -> bool {
    PERSIAN_LETTERS.contains(c) || c == ZWNJ || KEPT_PUNCT.contains(c) || c == ' '
}

fn tidy_zwnj(text: &str) -> String {
    let text = ZWNJ_RUN_RE.replace_all(text, "‌");
    let text = ZWNJ_SPACE_RE.replace_all(&text, |captures: &Captures<'_>| {
        if captures[0].contains(' ') {
            " "
        } else {
            "‌"
        }
    });
    let chars: Vec<char> = text.chars().collect();
    chars
        .iter()
        .enumerate()
        .filter_map(|(i, &c)| {
            if c != ZWNJ {
                return Some(c);
            }
            let letter_before = i > 0 && PERSIAN_LETTERS.contains(chars[i - 1]);
            let letter_after = i + 1 < chars.len() && PERSIAN_LETTERS.contains(chars[i + 1]);
            (letter_before && letter_after).then_some(c)
        })
        .collect()
}

/// Fold Persian text onto the spelling used by Cilla's training manifests.
///
/// This intentionally has no romanized-phoneme pass-through: Latin input is
/// removed just as it is by `normalize_fa.normalize()`.
#[must_use]
pub fn normalize(text: &str) -> String {
    let mut text: String = text.nfc().collect();
    text = INVISIBLES.replace_all(&text, "").into_owned();
    text = DIACRITICS.replace_all(&text, "").into_owned();
    text = text
        .chars()
        .flat_map(|c| match fold_char(c) {
            Some(mapped) => mapped.chars().collect::<Vec<_>>(),
            None => vec![c],
        })
        .collect::<String>();
    text = text.chars().map(fold_digit).collect();
    // Number-internal separators precede both percent handling and digit runs.
    text = text.replace('٬', "").replace('٫', ".");
    text = PERCENT_RE.replace_all(&text, " درصد ").into_owned();
    text = numbers_to_words(&text);
    text = text
        .chars()
        .flat_map(|c| match map_punctuation(c) {
            Some(mapped) => mapped.chars().collect::<Vec<_>>(),
            None => vec![c],
        })
        .collect::<String>();
    text = text
        .chars()
        .map(|c| if is_allowed(c) { c } else { ' ' })
        .collect();
    text = tidy_zwnj(&text);
    text = SPACE_BEFORE_PUNCT_RE.replace_all(&text, "$1").into_owned();

    // Rust regex has no backreferences, so collapse `([punct])\1+` directly.
    let mut deduplicated = String::with_capacity(text.len());
    for c in text.chars() {
        if KEPT_PUNCT.contains(c) && deduplicated.ends_with(c) {
            continue;
        }
        deduplicated.push(c);
    }
    text = WHITESPACE_RE.replace_all(&deduplicated, " ").into_owned();
    text = python_trim(&text).to_owned();
    text.trim_start_matches(|c| c == ' ' || KEPT_PUNCT.contains(c))
        .to_owned()
}

/// Trim generation-leading/trailing silence using the reference's 20 ms RMS
/// windows, retaining `keep_ms` on either side of the detected loud windows.
///
/// # Panics
///
/// Like Python's zero-step `range`, this panics when `sample_rate < 50` makes
/// the 20 ms window empty. Non-finite `keep_ms` also cannot be represented as a
/// sample margin.
#[must_use]
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]
pub fn trim_silence(audio: &[f32], sample_rate: usize, keep_ms: f32) -> Vec<f32> {
    if audio.is_empty() {
        return Vec::new();
    }
    let rms = (audio
        .iter()
        .map(|&sample| {
            let sample = f64::from(sample);
            sample * sample
        })
        .sum::<f64>()
        / audio.len() as f64)
        .sqrt();
    if rms <= 0.0 {
        return audio.to_vec();
    }

    let win = (0.02 * sample_rate as f64) as usize;
    let threshold = 0.04 * rms;
    let stop = audio.len().saturating_sub(win).max(1);
    let mut loud = Vec::new();
    // step_by(0), like Python range(..., step=0), rejects invalid tiny rates.
    for i in (0..stop).step_by(win) {
        let end = (i + win).min(audio.len());
        let window = &audio[i..end];
        let window_rms = (window
            .iter()
            .map(|&sample| {
                let sample = f64::from(sample);
                sample * sample
            })
            .sum::<f64>()
            / window.len() as f64)
            .sqrt();
        if window_rms > threshold {
            loud.push(i);
        }
    }
    if loud.is_empty() {
        return audio.to_vec();
    }

    let margin = (f64::from(keep_ms) / 1000.0 * sample_rate as f64) as usize;
    let start = loud[0].saturating_sub(margin);
    let end = (loud[loud.len() - 1] + win + margin).min(audio.len());
    audio[start..end].to_vec()
}

fn is_python_whitespace(c: char) -> bool {
    // Python additionally treats the four ASCII information separators as
    // whitespace; Rust's char::is_whitespace does not.
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

fn python_trim(text: &str) -> &str {
    text.trim_matches(is_python_whitespace)
}

fn python_trim_end(text: &str) -> &str {
    text.trim_end_matches(is_python_whitespace)
}

fn python_words(text: &str) -> Vec<&str> {
    text.split(is_python_whitespace)
        .filter(|word| !word.is_empty())
        .collect()
}

fn join_words(text: &str) -> String {
    python_words(text).join(" ")
}

#[derive(Clone, Copy)]
enum BreakKind {
    Hard,
    Soft,
}

impl BreakKind {
    fn matches(self, c: char) -> bool {
        match self {
            Self::Hard => matches!(c, '.' | '!' | '؟'),
            Self::Soft => matches!(c, '،' | '؛' | ':'),
        }
    }
}

fn whitespace_ranges(text: &str) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut start = None;
    for (index, c) in text.char_indices() {
        if is_python_whitespace(c) {
            start.get_or_insert(index);
        } else if let Some(start) = start.take() {
            ranges.push((start, index));
        }
    }
    if let Some(start) = start {
        ranges.push((start, text.len()));
    }
    ranges
}

/// Equivalent to `[p.strip() for p in pattern.split(piece) if p.strip()]`.
fn split_at_breaks(piece: &str, kind: BreakKind) -> Vec<String> {
    let mut parts = Vec::new();
    let mut start = 0;
    for &(ws_start, ws_end) in &whitespace_ranges(piece) {
        let preceded_by_break = piece[..ws_start]
            .chars()
            .next_back()
            .is_some_and(|c| kind.matches(c));
        if preceded_by_break {
            let part = python_trim(&piece[start..ws_start]);
            if !part.is_empty() {
                parts.push(part.to_owned());
            }
            start = ws_end;
        }
    }
    let part = python_trim(&piece[start..]);
    if !part.is_empty() {
        parts.push(part.to_owned());
    }
    parts
}

fn split_by(piece: &str, kind: BreakKind) -> Vec<String> {
    let parts = split_at_breaks(piece, kind);
    if parts.len() > 1 { parts } else { Vec::new() }
}

fn binds_to_next(word: &str) -> bool {
    word.ends_with(EZAFE_MARK)
}

fn pack<F: FnMut(&str) -> usize>(
    words: &[&str],
    count_tokens: &mut F,
    max_tokens: usize,
    n_chunks: usize,
    target: usize,
) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    for &word in words {
        let trial = if current.is_empty() {
            word.to_owned()
        } else {
            format!("{current} {word}")
        };
        let owed = out.len() < n_chunks - 1;
        let bound = !current.is_empty()
            && python_words(&current)
                .last()
                .is_some_and(|word| binds_to_next(word));
        let over_budget = !current.is_empty() && !bound && {
            let fits = count_tokens(&trial) <= max_tokens;
            !fits || (owed && count_tokens(&trial) > target)
        };
        if over_budget {
            out.push(std::mem::replace(&mut current, word.to_owned()));
        } else {
            current = trial;
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

fn recurse_piece<F: FnMut(&str) -> usize>(
    piece: &str,
    count_tokens: &mut F,
    max_tokens: usize,
) -> Vec<String> {
    if count_tokens(piece) <= max_tokens {
        return vec![piece.to_owned()];
    }
    for kind in [BreakKind::Hard, BreakKind::Soft] {
        let parts = split_by(piece, kind);
        if !parts.is_empty() {
            return parts
                .iter()
                .flat_map(|part| recurse_piece(part, count_tokens, max_tokens))
                .collect();
        }
    }

    let words = python_words(piece);
    let total = count_tokens(piece);
    let mut n_chunks = total.div_ceil(max_tokens).max(1);
    let mut chunks = Vec::new();
    for _ in 0..4 {
        let target = total.div_ceil(n_chunks);
        chunks = pack(&words, count_tokens, max_tokens, n_chunks, target);
        if chunks.len() <= n_chunks {
            return chunks;
        }
        n_chunks = chunks.len();
    }
    chunks
}

fn ends_with_break(text: &str) -> bool {
    python_trim_end(text)
        .chars()
        .next_back()
        .is_some_and(|c| BREAK_CHARS.contains(&c))
}

fn split_text<F: FnMut(&str) -> usize>(
    text: &str,
    count_tokens: &mut F,
    max_tokens: usize,
    keep_punct_boundaries: bool,
    min_tokens: usize,
) -> Vec<String> {
    let text = join_words(text);
    if text.is_empty() {
        return Vec::new();
    }

    let mut parts = if keep_punct_boundaries {
        let mut pieces = vec![text];
        for kind in [BreakKind::Hard, BreakKind::Soft] {
            pieces = pieces
                .iter()
                .flat_map(|piece| {
                    let split = split_by(piece, kind);
                    if split.is_empty() {
                        vec![piece.clone()]
                    } else {
                        split
                    }
                })
                .collect();
        }
        pieces
            .iter()
            .flat_map(|piece| recurse_piece(piece, count_tokens, max_tokens))
            .collect()
    } else {
        recurse_piece(&text, count_tokens, max_tokens)
    };

    let mut merged: Vec<String> = Vec::new();
    for chunk in parts.drain(..) {
        let keep_apart = keep_punct_boundaries
            && !merged.is_empty()
            && ends_with_break(&merged[merged.len() - 1])
            && count_tokens(&merged[merged.len() - 1]) >= min_tokens;
        let combined = merged.last().map(|previous| format!("{previous} {chunk}"));
        if !merged.is_empty()
            && !keep_apart
            && count_tokens(combined.as_deref().unwrap()) <= max_tokens
        {
            *merged.last_mut().unwrap() = combined.unwrap();
        } else {
            merged.push(chunk);
        }
    }

    // Pull words left-to-right into a short tail, never across a punctuation
    // boundary and never below the neighbour's own minimum.
    for i in (1..merged.len()).rev() {
        if count_tokens(&merged[i]) >= min_tokens {
            continue;
        }
        if ends_with_break(&merged[i - 1]) {
            continue;
        }
        while count_tokens(&merged[i]) < min_tokens {
            let words = python_words(&merged[i - 1]);
            if words.len() < 2 {
                break;
            }
            let shortened = words[..words.len() - 1].join(" ");
            if count_tokens(&shortened) < min_tokens {
                break;
            }
            let moved_word = words[words.len() - 1].to_owned();
            merged[i - 1] = shortened;
            merged[i] = format!("{moved_word} {}", merged[i]);
        }
    }
    merged
}

/// Plan one chunk per sentence, merging short neighbours and splitting only
/// sentences that exceed `max_tokens`.
///
/// # Panics
///
/// Like the Python division by `max_tokens`, this panics if `max_tokens` is
/// zero and a long sentence reaches word packing. The callback may also panic.
#[must_use]
pub fn split_sentences<F: FnMut(&str) -> usize>(
    text: &str,
    mut count_tokens: F,
    max_tokens: usize,
    min_tokens: usize,
) -> Vec<String> {
    let text = join_words(text);
    let mut out: Vec<String> = Vec::new();
    for sentence in split_at_breaks(&text, BreakKind::Hard) {
        let short = count_tokens(&sentence) < min_tokens
            || (!out.is_empty() && count_tokens(&out[out.len() - 1]) < min_tokens);
        let combined = out.last().map(|previous| format!("{previous} {sentence}"));
        if !out.is_empty() && short && count_tokens(combined.as_deref().unwrap()) <= max_tokens {
            *out.last_mut().unwrap() = combined.unwrap();
        } else if count_tokens(&sentence) > max_tokens {
            out.extend(split_text(
                &sentence,
                &mut count_tokens,
                max_tokens,
                false,
                min_tokens,
            ));
        } else {
            out.push(sentence);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word_tokens(text: &str) -> usize {
        python_words(text).len()
    }

    fn weighted_tokens(text: &str) -> usize {
        python_words(text).iter().map(|word| word.len()).sum()
    }

    #[test]
    fn sentence_end_matches_reference_including_empty_input() {
        for (input, expected) in [
            ("", ""),
            (" \t\n", ""),
            (" سلام ", "سلام."),
            ("سلام.", "سلام."),
            ("سلام؟", "سلام؟"),
            ("سلام!", "سلام!"),
            ("سلام،", "سلام،."),
        ] {
            assert_eq!(with_end(input), expected);
        }
    }

    #[test]
    fn numbers_match_reference_words() {
        for (number, expected) in [
            (0, "صفر"),
            (11, "یازده"),
            (21, "بیست و یک"),
            (115, "صد و پانزده"),
            (121, "صد و بیست و یک"),
            (999, "نهصد و نود و نه"),
            (1_000, "هزار"),
            (1_001, "هزار و یک"),
            (1_100, "هزار و صد"),
            (1_402, "هزار و چهارصد و دو"),
            (1_000_000, "یک میلیون"),
            (1_001_000, "یک میلیون و هزار"),
            (1_000_000_000, "یک میلیارد"),
            (1_000_000_000_000, "یک تریلیون"),
            (
                1_001_001_001_001,
                "یک تریلیون و یک میلیارد و یک میلیون و هزار و یک",
            ),
        ] {
            assert_eq!(number_to_words(number), expected, "{number}");
        }
    }

    #[test]
    fn normalization_composes_folds_and_removes_marks() {
        assert_eq!(normalize("ا\u{0653}"), "آ");
        assert_eq!(normalize("سلام\u{200b}دنیا"), "سلامدنیا");
        assert_eq!(
            normalize(" ي ك ة أ إ ٱ ؤ ى ۍ ې ڪ ۀ ٲ ٳ ۂ ۃ ء ـ "),
            "ی ک ه ا ا ا و ی ی ی ک ه ا ا ه ه"
        );
        assert_eq!(normalize("مَی\u{0640}رود"), "میرود");
        // Unlike normalize_for_model, normalize has no phoneme special case.
        assert_eq!(normalize("salam"), "");
    }

    #[test]
    fn normalization_reads_numbers_and_separators_in_python_order() {
        for (input, expected) in [
            ("۱٬۲۵۰٬۰۰۰", "یک میلیون و دویست و پنجاه هزار"),
            ("۳٫۵", "سه ممیز پنج دهم"),
            ("۱٫۲۳۰", "یک ممیز بیست و سه صدم"),
            ("۱٫۰۰۱", "یک ممیز یک هزارم"),
            ("۱٫۰۰۰۱", "یک ممیز صفر صفر صفر یک"),
            ("۱۲٫۳۴۵۶", "دوازده ممیز سه چهار پنج شش"),
            ("۱۲,۳۴۵", "دوازده هزار و سیصد و چهل و پنج"),
            ("۱۲،۳۴۵", "دوازده، سیصد و چهل و پنج"),
            ("۱۲٬۳۴۵", "دوازده هزار و سیصد و چهل و پنج"),
            ("۱۲٬۳۴", "هزار و دویست و سی و چهار"),
            ("۰۹۱۲۱۲۳", "صفر نه یک دو یک دو سه"),
            ("۰۱", "صفر یک"),
            (
                "۱۲۳۴۵۶۷۸۹۰۱۲۳",
                "یک دو سه چهار پنج شش هفت هشت نه صفر یک دو سه",
            ),
            (
                "۱۲۳۴۵۶۷۸۹۰۱۲",
                "صد و بیست و سه میلیارد و چهارصد و پنجاه و شش میلیون و هفتصد و هشتاد و نه هزار و دوازده",
            ),
            ("۱۲.۳۴.۵۶", "دوازده ممیز سی و چهار صدم. پنجاه و شش"),
            ("۱٢", "دوازده"),
            ("𝟙𝟚", "دوازده"),
        ] {
            assert_eq!(normalize(input), expected, "{input}");
        }
    }

    #[test]
    fn normalization_handles_percent_punctuation_and_whitespace() {
        assert_eq!(normalize("سلام ۱۲٪"), "سلام دوازده درصد");
        assert_eq!(normalize("۱۲%"), "دوازده درصد");
        assert_eq!(normalize("سلام… خوب؟"), "سلام. خوب؟");
        assert_eq!(normalize("«سلام» — دنیا!"), "سلام دنیا!");
        assert_eq!(normalize("؟! سلام"), "سلام");
        assert_eq!(normalize("سلام؟؟!!"), "سلام؟!");
        assert_eq!(normalize("سلام . دنیا"), "سلام. دنیا");
        assert_eq!(normalize("سلام\u{a0}دنیا"), "سلام دنیا");
        assert_eq!(normalize("سلام؟ خوب!"), "سلام؟ خوب!");
    }

    #[test]
    fn zwnj_is_kept_only_between_persian_letters() {
        for (input, expected) in [
            ("می\u{200c}رود", "می\u{200c}رود"),
            ("می\u{200c}\u{200c}رود", "می\u{200c}رود"),
            ("می \u{200c} رود", "می رود"),
            ("می\u{200c} رود", "می رود"),
            ("می \u{200c}رود", "می رود"),
            ("می\u{200c}", "می"),
            ("\u{200c}می", "می"),
            ("می\u{200c}.", "می."),
        ] {
            assert_eq!(normalize(input), expected, "{input:?}");
        }
    }

    #[test]
    fn sentence_split_merges_short_neighbours() {
        let text = "یک دو. سه چهار. پنج شش هفت هشت نه ده.";
        assert_eq!(
            split_sentences(text, word_tokens, 20, 4),
            ["یک دو. سه چهار.", "پنج شش هفت هشت نه ده."]
        );
        assert_eq!(
            split_sentences("یک دو. سه چهار. پنج شش.", word_tokens, 20, 4),
            ["یک دو. سه چهار. پنج شش."]
        );
        assert_eq!(
            split_sentences("  aa   bb. \n cc\tdd  ", word_tokens, 4, 2),
            ["aa bb.", "cc dd"]
        );
        assert!(split_sentences(" \n\t ", word_tokens, 4, 2).is_empty());
    }

    #[test]
    fn long_sentences_use_hard_then_soft_breaks() {
        let text = "و1 و2 و3 و4، و5 و6 و7 و8؛ و9 و10 و11 و12";
        assert_eq!(
            split_sentences(text, word_tokens, 5, 2),
            ["و1 و2 و3 و4،", "و5 و6 و7 و8؛", "و9 و10 و11 و12"]
        );
    }

    #[test]
    fn word_packing_spreads_chunks_evenly() {
        let text = (1..=12)
            .map(|n| format!("و{n}"))
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(
            split_sentences(&text, word_tokens, 5, 3),
            ["و1 و2 و3 و4", "و5 و6 و7 و8", "و9 و10 و11 و12"]
        );

        // Whole-piece counts determine the target, while individual word
        // widths determine where the greedy pack can actually break.
        assert_eq!(
            split_text("a bb c dd e ff g hh i", &mut weighted_tokens, 7, false, 3,),
            ["a bb c dd e", "ff g hh i"]
        );
    }

    #[test]
    fn runt_rebalancing_moves_words_but_respects_limits() {
        let words = (0..13)
            .map(|n| format!("w{n}"))
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(
            split_sentences(&words, word_tokens, 4, 3),
            ["w0 w1 w2 w3", "w4 w5 w6 w7", "w8 w9 w10", "w11 w12"]
        );
        assert_eq!(
            split_sentences("a. b c d e f g h", word_tokens, 3, 2),
            ["a.", "b c d", "e f", "g h"]
        );
        // At this higher floor the predecessor cannot donate a word.
        assert_eq!(
            split_sentences("a. b c d e f g h", word_tokens, 3, 3),
            ["a.", "b c d", "e f g", "h"]
        );
    }

    #[test]
    fn token_lengths_are_unicode_scalar_counts() {
        assert_eq!(
            split_sentences(
                "یک دو سه چهار پنج شش. هفت هشت.",
                |text| text.chars().count(),
                12,
                5,
            ),
            ["یک دو سه", "چهار پنج شش.", "هفت هشت."]
        );
    }

    #[test]
    fn trim_silence_matches_window_and_margin_math() {
        let mut audio = vec![0.0; 400];
        audio[200..240].fill(1.0);
        assert_eq!(trim_silence(&audio, 1_000, 120.0), audio[80..360].to_vec());
        assert_eq!(trim_silence(&audio, 1_000, 0.0), audio[200..240].to_vec());

        let zeros = vec![0.0; 100];
        assert_eq!(trim_silence(&zeros, 1_000, 120.0), zeros);
        assert!(trim_silence(&[], 24_000, 120.0).is_empty());
    }

    #[test]
    fn trim_silence_retains_reference_exclusive_final_window() {
        // At len=100 and win=20, range(0, len-win, win) visits 0,20,40,60;
        // the 80..100 window is not inspected by the Python implementation.
        let mut audio = vec![0.0; 100];
        audio[80..].fill(1.0);
        assert_eq!(trim_silence(&audio, 1_000, 0.0), audio);

        audio[60..80].fill(1.0);
        assert_eq!(trim_silence(&audio, 1_000, 0.0), audio[60..80].to_vec());
    }
}
