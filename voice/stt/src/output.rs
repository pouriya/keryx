use std::fmt::Write as _;

use crate::Transcript;

/// Writes the complete plain-text transcript with one segment per line.
#[must_use]
pub fn text(transcript: &Transcript) -> String {
    let mut output = transcript
        .segments
        .iter()
        .map(|segment| segment.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    if !output.is_empty() {
        output.push('\n');
    }
    output
}

/// Serializes all metadata and recognized segments as UTF-8 JSON.
///
/// # Errors
/// Returns an error only if serialization fails.
pub fn json(transcript: &Transcript) -> serde_json::Result<String> {
    serde_json::to_string_pretty(transcript)
}

/// Creates SRT subtitles from VAD chunk boundaries, not unreliable model timestamp tokens.
#[must_use]
pub fn srt(transcript: &Transcript) -> String {
    let mut output = String::new();
    for (index, segment) in transcript.segments.iter().enumerate() {
        let _ = writeln!(output, "{}", index + 1);
        let _ = writeln!(
            output,
            "{} --> {}",
            timestamp(segment.start_us),
            timestamp(segment.end_us)
        );
        output.push_str(&segment.text);
        output.push_str("\n\n");
    }
    output
}

fn timestamp(microseconds: u64) -> String {
    let milliseconds = microseconds / 1_000;
    format!(
        "{:02}:{:02}:{:02},{:03}",
        milliseconds / 3_600_000,
        milliseconds / 60_000 % 60,
        milliseconds / 1_000 % 60,
        milliseconds % 1_000,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Language, Segment};

    fn transcript() -> Transcript {
        Transcript {
            text: "سلام.\nHello.".to_string(),
            language: Language::Farsi,
            duration_us: 2_345_678,
            segments: vec![
                Segment {
                    start_us: 0,
                    end_us: 1_234_567,
                    text: "سلام.".to_string(),
                    language: Language::Farsi,
                },
                Segment {
                    start_us: 1_234_567,
                    end_us: 2_345_678,
                    text: "Hello.".to_string(),
                    language: Language::Farsi,
                },
            ],
        }
    }

    #[test]
    fn formats_are_deterministic() {
        let input = transcript();
        assert_eq!(text(&input), "سلام.\nHello.\n");
        assert_eq!(
            srt(&input),
            "1\n00:00:00,000 --> 00:00:01,234\nسلام.\n\n2\n00:00:01,234 --> 00:00:02,345\nHello.\n\n"
        );
        let json = json(&input).unwrap();
        assert!(json.contains("\"start_us\": 1234567"));
        assert!(json.contains("سلام."));
    }

    #[test]
    fn empty_transcript_has_empty_text_and_srt() {
        let mut input = transcript();
        input.segments.clear();
        input.text.clear();
        assert_eq!(text(&input), "");
        assert_eq!(srt(&input), "");
    }

    #[test]
    fn long_timestamp_is_formatted() {
        assert_eq!(timestamp(3_725_987_654), "01:02:05,987");
    }
}
