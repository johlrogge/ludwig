//! The value of a secret, taken from the JSON that bws prints by hand: a parser would
//! decode it into buffers of its own, and leave those behind unwiped.

use zeroize::Zeroizing;

/// The string `field` of the object in `json`, decoded into room that is wiped, or `None`
/// if there is no such field or `json` isn't an object.
pub fn field(json: &[u8], field: &str) -> Option<Zeroizing<Vec<u8>>> {
    let mut at = Reader { json, at: 0 };
    at.expect(b'{')?;
    if at.peek()? == b'}' {
        return None;
    }
    loop {
        let mut name = Zeroizing::new(Vec::new());
        at.string(&mut name)?;
        at.expect(b':')?;
        if name.as_slice() == field.as_bytes() {
            // A decoded string is never longer than its text, so this room never grows.
            let mut value = Zeroizing::new(Vec::with_capacity(json.len()));
            at.string(&mut value)?;
            return Some(value);
        }
        at.skip()?;
        match at.next()? {
            b',' => continue,
            _ => return None,
        }
    }
}

/// The string fields `key` and `value` of each object in the array `json`, decoded into
/// room that is wiped, or `None` if `json` isn't such an array, or an object lacks one.
pub fn pairs(json: &[u8], key: &str, value: &str) -> Option<Vec<Pair>> {
    let mut at = Reader { json, at: 0 };
    at.expect(b'[')?;
    let mut pairs = Vec::new();
    if at.peek()? == b']' {
        at.next()?;
        return at.end().then_some(pairs);
    }
    loop {
        pairs.push(at.pair(key, value)?);
        match at.next()? {
            b',' => continue,
            b']' => return at.end().then_some(pairs),
            _ => return None,
        }
    }
}

/// A key and its value, both wiped when they are dropped.
pub type Pair = (Zeroizing<Vec<u8>>, Zeroizing<Vec<u8>>);

struct Reader<'a> {
    json: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    /// The next byte that isn't white space, without taking it.
    fn peek(&mut self) -> Option<u8> {
        while let Some(b' ' | b'\t' | b'\n' | b'\r') = self.json.get(self.at) {
            self.at += 1;
        }
        self.json.get(self.at).copied()
    }

    /// Whether nothing but white space is left.
    fn end(&mut self) -> bool {
        self.peek().is_none()
    }

    /// The fields `key` and `value` of the object that comes next.
    fn pair(&mut self, key: &str, value: &str) -> Option<Pair> {
        self.expect(b'{')?;
        let (mut found_key, mut found_value) = (None, None);
        if self.peek()? == b'}' {
            return None;
        }
        loop {
            let mut name = Zeroizing::new(Vec::new());
            self.string(&mut name)?;
            self.expect(b':')?;
            let wanted = match name.as_slice() {
                name if name == key.as_bytes() => Some(&mut found_key),
                name if name == value.as_bytes() => Some(&mut found_value),
                _ => None,
            };
            match wanted {
                // Twice is once too many.
                Some(Some(_)) => return None,
                Some(slot) => {
                    let mut text = Zeroizing::new(Vec::with_capacity(self.json.len()));
                    self.string(&mut text)?;
                    *slot = Some(text);
                }
                None => self.skip()?,
            }
            match self.next()? {
                b',' => continue,
                b'}' => return Some((found_key?, found_value?)),
                _ => return None,
            }
        }
    }

    fn next(&mut self) -> Option<u8> {
        let byte = self.peek()?;
        self.at += 1;
        Some(byte)
    }

    fn expect(&mut self, byte: u8) -> Option<()> {
        (self.next()? == byte).then_some(())
    }

    /// A string, decoded and added to `into`.
    fn string(&mut self, into: &mut Vec<u8>) -> Option<()> {
        self.expect(b'"')?;
        loop {
            let byte = *self.json.get(self.at)?;
            self.at += 1;
            match byte {
                b'"' => return Some(()),
                b'\\' => self.escape(into)?,
                byte if byte < 0x20 => return None,
                byte => into.push(byte),
            }
        }
    }

    fn escape(&mut self, into: &mut Vec<u8>) -> Option<()> {
        let byte = *self.json.get(self.at)?;
        self.at += 1;
        let plain = match byte {
            b'"' | b'\\' | b'/' => byte,
            b'b' => 0x08,
            b'f' => 0x0c,
            b'n' => b'\n',
            b'r' => b'\r',
            b't' => b'\t',
            b'u' => {
                let c = self.code_point()?;
                let mut room = [0; 4];
                into.extend_from_slice(c.encode_utf8(&mut room).as_bytes());
                return Some(());
            }
            _ => return None,
        };
        into.push(plain);
        Some(())
    }

    /// After `\u`: one, or a pair that stands for one beyond the first 65536.
    fn code_point(&mut self) -> Option<char> {
        let first = self.hex()?;
        if !(0xd800..0xdc00).contains(&first) {
            return char::from_u32(first);
        }
        let rest = self.json.get(self.at..self.at + 2)?;
        if rest != b"\\u" {
            return None;
        }
        self.at += 2;
        let second = self.hex()?;
        if !(0xdc00..0xe000).contains(&second) {
            return None;
        }
        char::from_u32(0x10000 + ((first - 0xd800) << 10) + (second - 0xdc00))
    }

    fn hex(&mut self) -> Option<u32> {
        let digits = self.json.get(self.at..self.at + 4)?;
        self.at += 4;
        let digits = std::str::from_utf8(digits).ok()?;
        u32::from_str_radix(digits, 16).ok()
    }

    /// Any value, without keeping it.
    fn skip(&mut self) -> Option<()> {
        match self.peek()? {
            b'"' => self.string(&mut Zeroizing::new(Vec::new())),
            open @ (b'{' | b'[') => {
                let close = if open == b'{' { b'}' } else { b']' };
                self.at += 1;
                if self.peek()? == close {
                    self.at += 1;
                    return Some(());
                }
                loop {
                    if open == b'{' {
                        self.string(&mut Zeroizing::new(Vec::new()))?;
                        self.expect(b':')?;
                    }
                    self.skip()?;
                    match self.next()? {
                        b',' => continue,
                        byte if byte == close => return Some(()),
                        _ => return None,
                    }
                }
            }
            _ => {
                let start = self.at;
                let plain = |b: &u8| b.is_ascii_alphanumeric() || b"+-.".contains(b);
                while self.json.get(self.at).is_some_and(plain) {
                    self.at += 1;
                }
                (self.at > start).then_some(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_value_is_found_past_other_fields_and_decoded() {
        let json = br#" {"object":"secret","id":"x","n":-1.5e3,"ok":true,"none":null,
            "tags":[{"a":["}",{}]},[]],"value":"-----BEGIN\n\tA\"\\\/\u00e9\ud83d\ude00",
            "after":"x"} "#;
        let value = field(json, "value").unwrap();
        assert_eq!(&value[..], "-----BEGIN\n\tA\"\\/é😀".as_bytes());
        assert_eq!(value.capacity(), json.len(), "it never grew");
        assert_eq!(&field(json, "id").unwrap()[..], b"x");
    }

    #[test]
    fn each_object_of_a_list_gives_its_key_and_value() {
        let json = br#" [{"object":"secret","key":"OS_PASSWORD","n":[1,{}],"value":"p\"w"},
            {"value":"","key":"EMPTY"}] "#;
        let found = pairs(json, "key", "value").unwrap();
        let shown: Vec<(&[u8], &[u8])> = found.iter().map(|(k, v)| (&k[..], &v[..])).collect();
        assert_eq!(
            shown,
            [(&b"OS_PASSWORD"[..], &b"p\"w"[..]), (b"EMPTY", b"")]
        );
        assert_eq!(pairs(b"[]", "key", "value").unwrap().len(), 0);
        for bad in [
            &br#"{"key":"a","value":"b"}"#[..],
            br#"[{"key":"a"}]"#,
            br#"[{"key":"a","value":"b","key":"c"}]"#,
            br#"[{"key":"a","value":1}]"#,
            br#"[{"key":"a","value":"b"}"#,
            br#"[{"key":"a","value":"b"}] x"#,
            br#"[{}]"#,
        ] {
            let shown = String::from_utf8_lossy(bad);
            assert!(pairs(bad, "key", "value").is_none(), "{shown}");
        }
    }

    #[test]
    fn what_isnt_a_string_field_of_an_object_is_none() {
        for json in [
            &br#"{"id":"x"}"#[..],
            br#"{}"#,
            br#"["value","x"]"#,
            br#"{"value":1}"#,
            br#"{"value":"x"#,
            br#"{"value":"\x"}"#,
            br#"{"value":"\ud83d"}"#,
            br#"{"id" "x","value":"y"}"#,
            b"{\"value\":\"a\nb\"}",
            b"",
        ] {
            let shown = String::from_utf8_lossy(json);
            assert!(field(json, "value").is_none(), "{shown}");
        }
    }
}
