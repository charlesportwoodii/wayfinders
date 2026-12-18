use ring::digest;
use subtle::ConstantTimeEq;

/// The wire form of an API token: `wf_<id>_<secret>`.
///
/// The id travels inside the token, so a check is one map lookup, and the prefix gives the
/// value a shape that secret scanners recognise.
pub struct TokenFormat;

impl TokenFormat {
    pub const PREFIX: &'static str = "wf_";
    pub const ID_LEN: usize = 8;
    pub const SECRET_LEN: usize = 32;
    const ALPHABET: &'static [u8] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";

    /// A new `(id, secret)` pair, or `None` when the system random source fails.
    pub fn mint() -> Option<(String, String)> {
        Some((Self::random(Self::ID_LEN)?, Self::random(Self::SECRET_LEN)?))
    }

    pub fn compose(id: &str, secret: &str) -> String {
        format!("{}{id}_{secret}", Self::PREFIX)
    }

    /// Splits a presented value into `(id, secret)`, or `None` when it is not this format.
    pub fn parse(presented: &str) -> Option<(&str, &str)> {
        let rest = presented.strip_prefix(Self::PREFIX)?;
        let (id, secret) = rest.split_once('_')?;
        let ok = id.len() == Self::ID_LEN
            && secret.len() == Self::SECRET_LEN
            && id.bytes().all(|b| b.is_ascii_alphanumeric())
            && secret.bytes().all(|b| b.is_ascii_alphanumeric());
        ok.then_some((id, secret))
    }

    /// Lowercase hex SHA-256 of the secret.
    pub fn hash(secret: &str) -> String {
        digest::digest(&digest::SHA256, secret.as_bytes())
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// Constant-time check of a secret against a stored hash.
    pub fn matches(hash: &str, secret: &str) -> bool {
        Self::hash(secret).as_bytes().ct_eq(hash.as_bytes()).into()
    }

    /// `len` characters from the alphabet. Bytes at or above the largest multiple of the
    /// alphabet size are dropped, so every character is equally likely.
    fn random(len: usize) -> Option<String> {
        let limit = (256 / Self::ALPHABET.len() * Self::ALPHABET.len()) as u8;
        let mut out = String::with_capacity(len);
        let mut buf = [0u8; 64];
        while out.len() < len {
            getrandom::fill(&mut buf).ok()?;
            for b in buf.iter().filter(|b| **b < limit) {
                if out.len() == len {
                    break;
                }
                out.push(Self::ALPHABET[usize::from(*b) % Self::ALPHABET.len()] as char);
            }
        }
        Some(out)
    }
}
