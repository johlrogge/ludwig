//! Whether what an errand printed holds its secret, as it is or in a common encoding. The
//! arguments that an entry allows are the boundary; this is a backstop, for a command that
//! prints its environment or echoes what it was given.
//!
//! Every copy of the secret made here, encoded or not, is wiped when it is dropped, and so
//! is every changed copy of the output.

use base64::Engine;
use base64::engine::general_purpose::{STANDARD_NO_PAD, URL_SAFE_NO_PAD};
use zeroize::Zeroizing;

/// Whether `output` holds `secret`: as it is; in hex, of either case; percent-encoded,
/// whichever bytes the encoder left as they were and with `+` for a space or not; or in
/// base64, standard or URL-safe, padded or not, at any of the three places in a group
/// of three bytes where it may begin.
pub fn holds(output: &[u8], secret: &[u8]) -> bool {
    if contains(output, secret) {
        return true;
    }
    let lower = Zeroizing::new(output.to_ascii_lowercase());
    if contains(&lower, &hex(secret)) {
        return true;
    }
    let decoded = [false, true].map(|plus| percent_decoded(output, plus));
    if decoded.iter().any(|decoded| contains(decoded, secret)) {
        return true;
    }
    let engines = [STANDARD_NO_PAD, URL_SAFE_NO_PAD];
    let mut encoded = engines
        .iter()
        .flat_map(|engine| (0..3).map(|at| base64(engine, secret, at)));
    encoded.any(|core| !core.is_empty() && contains(output, &core))
}

/// The shortest start of a form of the secret that the end of cut output may not have: a
/// shorter one is too common to tell, and tells too little.
const SHORTEST_START: usize = 4;

/// Whether output that was cut after `kept` holds `secret`, given what came right after the
/// cut, `beyond`: whole across the cut, or begun at the end of `kept`. `None` if it can't
/// be told: `beyond` may be up to `margin` long, too short to hold every form of the secret
/// twice over.
pub fn holds_cut(kept: &[u8], beyond: &[u8], margin: usize, secret: &[u8]) -> Option<bool> {
    if 2 * longest_form(secret) + 4 > margin {
        return None;
    }
    let mut both = Zeroizing::new(Vec::with_capacity(kept.len() + beyond.len()));
    both.extend_from_slice(kept);
    both.extend_from_slice(beyond);
    Some(holds(&both, secret) || ends_with_a_start(kept, secret))
}

/// The longest that a form of the secret is: percent-encoded, every byte as `%XY`.
fn longest_form(secret: &[u8]) -> usize {
    3 * secret.len()
}

/// Whether `output` ends with the start of a form of the secret, of at least
/// [`SHORTEST_START`] bytes.
fn ends_with_a_start(output: &[u8], secret: &[u8]) -> bool {
    let tail = &output[output.len().saturating_sub(longest_form(secret))..];
    let lower = Zeroizing::new(tail.to_ascii_lowercase());
    let decoded = [false, true].map(|plus| percent_decoded(escapes_whole(tail), plus));
    let engines = [STANDARD_NO_PAD, URL_SAFE_NO_PAD];
    let cores = engines
        .iter()
        .flat_map(|engine| (0..3).map(|at| base64(engine, secret, at)));
    let starts = |text: &[u8], form: &[u8]| {
        (SHORTEST_START.min(form.len())..=form.len()).any(|k| k > 0 && text.ends_with(&form[..k]))
    };
    // Every byte escaped, which decoding the tail can't tell from a broken escape.
    let digits = hex(secret);
    let mut escaped = Zeroizing::new(Vec::with_capacity(longest_form(secret)));
    for pair in digits.chunks(2) {
        escaped.push(b'%');
        escaped.extend_from_slice(pair);
    }
    starts(tail, secret)
        || starts(&lower, &hex(secret))
        || starts(&lower, &escaped)
        || decoded.iter().any(|decoded| starts(decoded, secret))
        || cores.into_iter().any(|core| starts(tail, &core))
}

/// `text` without an escape that the cut began but did not finish: a last `%`, or `%` and
/// one hex digit.
fn escapes_whole(text: &[u8]) -> &[u8] {
    let begun = match text {
        [.., b'%'] => 1,
        [.., b'%', digit] if digit.is_ascii_hexdigit() => 2,
        _ => 0,
    };
    &text[..text.len() - begun]
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    needle.len() <= haystack.len() && haystack.windows(needle.len()).any(|part| part == needle)
}

fn hex(bytes: &[u8]) -> Zeroizing<Vec<u8>> {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut hex = Zeroizing::new(Vec::with_capacity(2 * bytes.len()));
    for byte in bytes {
        hex.push(DIGITS[usize::from(byte >> 4)]);
        hex.push(DIGITS[usize::from(byte & 0xf)]);
    }
    hex
}

/// `%XY` as the byte it stands for, and `+` as a space if `plus`; the rest as it is.
fn percent_decoded(text: &[u8], plus: bool) -> Zeroizing<Vec<u8>> {
    let digit = |c: u8| {
        char::from(c)
            .to_digit(16)
            .and_then(|d| u8::try_from(d).ok())
    };
    let mut decoded = Zeroizing::new(Vec::with_capacity(text.len()));
    let mut at = 0;
    while at < text.len() {
        let pair = text
            .get(at + 1..at + 3)
            .map(|pair| (digit(pair[0]), digit(pair[1])));
        match (text[at], pair) {
            (b'%', Some((Some(high), Some(low)))) => {
                decoded.push(high << 4 | low);
                at += 3;
            }
            (b'+', _) if plus => {
                decoded.push(b' ');
                at += 1;
            }
            (byte, _) => {
                decoded.push(byte);
                at += 1;
            }
        }
    }
    decoded
}

/// The characters of base64 that `secret` alone decides when it begins `at` bytes into a
/// group of three, whatever comes before and after it. Padding comes after those, so the
/// padded encoding holds them too.
fn base64(engine: &impl Engine, secret: &[u8], at: usize) -> Zeroizing<Vec<u8>> {
    let mut bytes = Zeroizing::new(Vec::with_capacity(at + secret.len()));
    bytes.resize(at, 0);
    bytes.extend_from_slice(secret);
    let length = base64::encoded_len(bytes.len(), false).unwrap_or(0);
    let mut encoded = Zeroizing::new(vec![0; length]);
    let written = engine
        .encode_slice(&bytes[..], &mut encoded[..])
        .unwrap_or(0);
    let first = (8 * at).div_ceil(6);
    let last = (8 * bytes.len() / 6).min(written);
    match first < last {
        true => Zeroizing::new(encoded[first..last].to_vec()),
        false => Zeroizing::new(Vec::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::engine::general_purpose::{STANDARD, URL_SAFE};

    /// Has bytes that standard and URL-safe base64 encode differently, in every alignment.
    const SECRET: &[u8] = b"ghp_s3cr3t?>~\xfb\xff\xfe-token";

    fn around(middle: &[u8]) -> Vec<u8> {
        [&b"{\"login\":\"n\",\"note\":\""[..], middle, b"\"}\n"].concat()
    }

    #[test]
    fn output_without_the_secret_is_kept() {
        let output = around(b"nothing to see; ghp_s3cr3t but not all of it");
        assert!(!holds(&output, SECRET));
        assert!(!holds(b"", SECRET));
    }

    #[test]
    fn the_secret_as_it_is_or_in_hex_is_found() {
        assert!(holds(&around(SECRET), SECRET));
        let hex = hex(SECRET);
        let lower = String::from_utf8(hex.to_vec()).unwrap();
        assert!(lower.chars().any(|c| c.is_ascii_lowercase()));
        assert!(holds(&around(lower.as_bytes()), SECRET));
        assert!(holds(&around(lower.to_uppercase().as_bytes()), SECRET));
    }

    #[test]
    fn the_secret_percent_encoded_is_found_however_it_was_encoded() {
        let all: String = SECRET.iter().map(|b| format!("%{b:02X}")).collect();
        let lower = all.to_lowercase();
        let some: String = SECRET
            .iter()
            .map(|&b| match b.is_ascii_alphanumeric() {
                true => char::from(b).to_string(),
                false => format!("%{b:02X}"),
            })
            .collect();
        for encoded in [all, lower, some] {
            assert!(holds(&around(encoded.as_bytes()), SECRET), "{encoded}");
        }
        let spaced = b"pass word";
        assert!(holds(b"p=pass+word&x=1", spaced));
        assert!(holds(b"p=pass%20word", spaced));
    }

    #[test]
    fn the_secret_in_base64_is_found_at_every_alignment_with_or_without_padding() {
        let engines = [STANDARD, URL_SAFE, STANDARD_NO_PAD, URL_SAFE_NO_PAD];
        for engine in &engines {
            for before in 0..6 {
                for after in 0..4 {
                    let data = [vec![b'u'; before], SECRET.to_vec(), vec![b'v'; after]].concat();
                    let encoded = engine.encode(&data);
                    assert!(
                        holds(&around(encoded.as_bytes()), SECRET),
                        "{encoded} ({before} before, {after} after)"
                    );
                }
            }
        }
        let standard = STANDARD.encode(SECRET);
        let url = URL_SAFE.encode(SECRET);
        assert_ne!(standard, url, "the secret tells the alphabets apart");
    }

    #[test]
    fn each_alignment_has_its_own_characters() {
        let cores: Vec<_> = (0..3)
            .map(|at| base64(&STANDARD_NO_PAD, SECRET, at))
            .collect();
        assert!(
            cores
                .iter()
                .all(|core| core.len() >= 4 * SECRET.len() / 3 - 3)
        );
        assert_ne!(cores[0], cores[1]);
        assert_ne!(cores[1], cores[2]);
        assert!(
            base64(&STANDARD_NO_PAD, b"x", 1).is_empty(),
            "too short to tell"
        );
    }

    /// The secret percent-encoded, with the bytes that `keep` says left as they are.
    fn percent(keep: impl Fn(u8) -> bool) -> Vec<u8> {
        let byte = |b: u8| match keep(b) {
            true => char::from(b).to_string(),
            false => format!("%{b:02X}"),
        };
        SECRET
            .iter()
            .map(|&b| byte(b))
            .collect::<String>()
            .into_bytes()
    }

    /// Every form of the secret that `holds` finds, as the output would have it, and how
    /// far into it the cut must be for the start alone to give it away: `None` for base64
    /// after other bytes, which begins with theirs.
    fn forms() -> Vec<(Vec<u8>, Option<usize>)> {
        let start = Some(SHORTEST_START);
        let unreserved = |b: u8| b.is_ascii_alphanumeric() || b"-_.~".contains(&b);
        let mut forms = vec![
            (SECRET.to_vec(), start),
            (hex(SECRET).to_vec(), start),
            (hex(SECRET).to_ascii_uppercase(), start),
            (percent(|_| false), start),
            (percent(unreserved), start),
            // "ghp%5F" is the first 4 bytes of the secret.
            (percent(|b| b.is_ascii_alphanumeric()), Some(6)),
        ];
        for engine in [STANDARD, URL_SAFE] {
            for before in 0..3 {
                let data = [vec![b'u'; before], SECRET.to_vec()].concat();
                forms.push((
                    engine.encode(&data).into_bytes(),
                    (before == 0).then_some(4),
                ));
            }
        }
        forms
    }

    #[test]
    fn a_secret_that_the_cut_splits_is_found_on_either_side() {
        const MARGIN: usize = 4096;
        for (form, start) in forms() {
            let printed = [vec![b'.'; 300], form.clone(), vec![b'.'; 300]].concat();
            for cut in 290..300 + form.len() + 10 {
                let (kept, rest) = printed.split_at(cut);
                let beyond = &rest[..rest.len().min(MARGIN)];
                assert!(
                    holds_cut(kept, beyond, MARGIN, SECRET) == Some(true),
                    "{} cut at {cut}",
                    String::from_utf8_lossy(&form)
                );
                // Even when nothing came after the cut to look at.
                let started = start.is_some_and(|start| cut >= 300 + start);
                if started && cut < 300 + form.len() {
                    assert!(
                        holds_cut(kept, b"", MARGIN, SECRET) == Some(true),
                        "cut at {cut}"
                    );
                }
            }
        }
    }

    #[test]
    fn cut_output_without_the_secret_is_kept_unless_it_cant_be_told() {
        let kept = vec![b'a'; 1000];
        assert_eq!(holds_cut(&kept, &[b'a'; 1000], 4096, SECRET), Some(false));
        assert_eq!(
            holds_cut(b"ends with ghp", b"", 4096, SECRET),
            Some(false),
            "too short to tell"
        );
        assert!(holds_cut(b"ends with ghp_", b"", 4096, SECRET) == Some(true));
        assert!(holds_cut(b"ends with ghp_s3cr3t%", b"", 4096, SECRET) == Some(true));
        assert!(holds_cut(b"ends with ghp_s3cr3t%3", b"", 4096, SECRET) == Some(true));
        assert!(
            holds_cut(b"ends with ghp%", b"", 4096, SECRET) == Some(false),
            "too short to tell"
        );
        let margin = 2 * longest_form(SECRET) + 3;
        assert_eq!(
            holds_cut(&kept, &[b'a'; 1000], margin, SECRET),
            None,
            "too long to tell"
        );
    }

    #[test]
    fn percent_decoding_leaves_what_is_no_escape() {
        let decoded = percent_decoded(b"100% %zz %4", false);
        assert_eq!(&decoded[..], b"100% %zz %4");
        assert_eq!(&percent_decoded(b"a%2fb+c", true)[..], b"a/b c");
        assert_eq!(&percent_decoded(b"a%2Fb+c", false)[..], b"a/b+c");
    }
}
