use std::sync::OnceLock;

use regex::Regex;

fn parts(value: &str) -> Option<(String, Option<usize>)> {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    let pattern = PATTERN.get_or_init(|| {
        Regex::new(r"(?i)^(?:(?:urn:)?isbn(?:-?(10|13)\b)?[\s:_-]*)?([0-9][0-9\s-]{8,}[0-9x])$")
            .unwrap()
    });
    let captures = pattern.captures(value.trim())?;
    let digits = captures[2]
        .replace(
            |character: char| character == '-' || character.is_whitespace(),
            "",
        )
        .to_ascii_uppercase();
    let declared = captures
        .get(1)
        .and_then(|label| label.as_str().parse().ok());
    matches!(digits.len(), 10 | 13).then_some((digits, declared))
}

pub(crate) fn looks_like_isbn(value: &str) -> bool {
    parts(value).is_some()
}

pub(crate) fn normalize_isbn(value: &str) -> Option<String> {
    let (digits, declared) = parts(value)?;
    if declared.is_some_and(|length| length != digits.len())
        || digits.bytes().all(|byte| byte == digits.as_bytes()[0])
    {
        return None;
    }
    let short = digits.len() == 10;
    if !(short || digits.starts_with("978") || digits.starts_with("979")) {
        return None;
    }
    let mut sum = 0;
    for (index, byte) in digits.bytes().enumerate() {
        let digit = match byte {
            b'0'..=b'9' => usize::from(byte - b'0'),
            b'X' if short && index == 9 => 10,
            _ => return None,
        };
        let weight = if short { 10 - index } else { [1, 3][index % 2] };
        sum += weight * digit;
    }
    let modulus = if short { 11 } else { 10 };
    sum.is_multiple_of(modulus).then_some(digits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn isbn_requires_a_complete_number_and_check_digit() {
        for (input, expected) in [
            ("URN:ISBN:978-0-306-40615-7", "9780306406157"),
            ("ISBN-13: 979 10 90636 07 1", "9791090636071"),
            ("isbn-10: 0-8044-2957-x", "080442957X"),
            ("0306406152", "0306406152"),
        ] {
            assert_eq!(normalize_isbn(input).as_deref(), Some(expected), "{input}");
        }
        for input in [
            "9780306406158",
            "ISBN 0-8044-2957-9",
            "0000000000",
            "4006381333931",
            "urn:uuid:0306406152",
            "ASIN:0306406152",
            "ISBN-10:9780306406157",
            "isbn-13:0306406152",
            "978030640615X",
            "03064X6152",
            "my 9780306406157 notes",
        ] {
            assert_eq!(normalize_isbn(input), None, "{input}");
        }
    }
}
