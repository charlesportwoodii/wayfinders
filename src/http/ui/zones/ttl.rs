pub struct Ttl;

impl Ttl {
    pub fn text(ttl: Option<u32>) -> String {
        let plural = |n: u32, unit: &str| {
            if n == 1 {
                format!("1 {unit}")
            } else {
                format!("{n} {unit}s")
            }
        };
        match ttl {
            None => "default".into(),
            Some(n) if n > 0 && n % 86_400 == 0 => plural(n / 86_400, "day"),
            Some(n) if n > 0 && n % 3_600 == 0 => plural(n / 3_600, "hour"),
            Some(n) if n > 0 && n % 60 == 0 => format!("{} min", n / 60),
            Some(n) => format!("{n} s"),
        }
    }

    /// Empty is the zone default. Else seconds, or a number with `s`, `m`, `h` or `d`.
    pub fn parse(s: &str) -> Result<Option<u32>, String> {
        let s = s.trim();
        if s.is_empty() {
            return Ok(None);
        }
        let bad =
            || "TTL must be seconds, like 300, or a number with m, h or d, like 5m".to_string();
        let (digits, mult) = match s.chars().last() {
            Some('s') => (&s[..s.len() - 1], 1u32),
            Some('m') => (&s[..s.len() - 1], 60),
            Some('h') => (&s[..s.len() - 1], 3_600),
            Some('d') => (&s[..s.len() - 1], 86_400),
            _ => (s, 1),
        };
        let n: u32 = digits.trim().parse().map_err(|_| bad())?;
        let secs = n
            .checked_mul(mult)
            .filter(|v| *v <= i32::MAX as u32)
            .ok_or_else(bad)?;
        Ok(Some(secs))
    }

    pub fn parse_secs(label: &str, s: &str) -> Result<u32, String> {
        s.trim()
            .parse::<u32>()
            .map_err(|_| format!("{label} must be a whole number of seconds"))
    }
}
