use std::fmt;
use std::str::FromStr;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::Random;

const LENGTH: usize = 32;

/// What a paired device proves itself with: 32 random bytes, as base64url in its cookie.
/// Never stored; only its [`TokenHash`] is.
#[derive(Clone, PartialEq, Eq)]
pub struct Token([u8; LENGTH]);

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("not a device key")]
pub struct BadToken;

impl Token {
    pub fn new(random: &mut dyn Random) -> Self {
        let mut bytes = [0; LENGTH];
        random.fill(&mut bytes);
        Self(bytes)
    }

    pub fn hash(&self) -> TokenHash {
        TokenHash(Sha256::digest(self.0).into())
    }
}

/// Doesn't show the token, which is as good as a password.
impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(…)")
    }
}

/// The base64url form, for the cookie.
impl fmt::Display for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&URL_SAFE_NO_PAD.encode(self.0))
    }
}

impl FromStr for Token {
    type Err = BadToken;

    fn from_str(text: &str) -> Result<Self, BadToken> {
        let bytes = URL_SAFE_NO_PAD.decode(text).map_err(|_| BadToken)?;
        Ok(Self(bytes.try_into().map_err(|_| BadToken)?))
    }
}

/// The SHA-256 of a token, as hex in the log. A token can't be had back from it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct TokenHash([u8; 32]);

impl TokenHash {
    pub(crate) fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl fmt::Debug for TokenHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "TokenHash({})", String::from(self.clone()))
    }
}

impl From<TokenHash> for String {
    fn from(hash: TokenHash) -> Self {
        hash.0.iter().map(|byte| format!("{byte:02x}")).collect()
    }
}

impl TryFrom<String> for TokenHash {
    type Error = BadToken;

    fn try_from(hex: String) -> Result<Self, BadToken> {
        if hex.len() != 64 || !hex.is_ascii() {
            return Err(BadToken);
        }
        let mut bytes = [0; 32];
        for (byte, pair) in bytes.iter_mut().zip(hex.as_bytes().chunks(2)) {
            let pair = std::str::from_utf8(pair).map_err(|_| BadToken)?;
            *byte = u8::from_str_radix(pair, 16).map_err(|_| BadToken)?;
        }
        Ok(Self(bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Counting;

    #[test]
    fn a_token_reads_back_from_its_cookie_and_its_hash_from_the_log() {
        let token = Token::new(&mut Counting(0));
        let text = token.to_string();
        assert_eq!(text.len(), 43);
        assert_eq!(text.parse::<Token>(), Ok(token.clone()));
        assert_eq!(format!("{token:?}"), "Token(…)");
        let json = serde_json::to_string(&token.hash()).unwrap();
        assert_eq!(
            json,
            "\"630dcd2966c4336691125448bbb25b4ff412a49c732db2c8abc1b8581bd710dd\""
        );
        assert_eq!(
            serde_json::from_str::<TokenHash>(&json).unwrap(),
            token.hash()
        );
    }

    #[test]
    fn anything_else_is_no_token() {
        for text in ["", "abc", &"A".repeat(44), "!!!!", &"é".repeat(43)] {
            assert_eq!(text.parse::<Token>(), Err(BadToken), "{text}");
        }
        for hex in ["00".repeat(31), "zz".repeat(32), "é".repeat(32)] {
            assert!(serde_json::from_value::<TokenHash>(hex.into()).is_err());
        }
    }
}
