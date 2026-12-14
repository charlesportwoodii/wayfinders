use super::view::DiffLine;

pub struct LineDiff;

impl LineDiff {
    /// Lines from `current` to `old`: `-` is on the live version only, `+` is on the old one only.
    /// Restoring `old` removes the first and brings back the second.
    pub fn between(current: &str, old: &str) -> Vec<DiffLine> {
        let a: Vec<&str> = current.lines().collect();
        let b: Vec<&str> = old.lines().collect();
        let line = |sign, cls, t: &str| DiffLine {
            cls,
            sign,
            text: t.to_string(),
        };
        let pre = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
        let post = a[pre..]
            .iter()
            .rev()
            .zip(b[pre..].iter().rev())
            .take_while(|(x, y)| x == y)
            .count();
        let (ma, mb) = (&a[pre..a.len() - post], &b[pre..b.len() - post]);
        let mut out: Vec<DiffLine> = a[..pre].iter().map(|t| line(" ", "", t)).collect();
        if ma.len().saturating_mul(mb.len()) > 4_000_000 {
            // Too large for the table: show it as one removal and one addition.
            out.extend(ma.iter().map(|t| line("\u{2212}", "del", t)));
            out.extend(mb.iter().map(|t| line("+", "add", t)));
        } else {
            // Longest common subsequence of the differing middle.
            let w = mb.len() + 1;
            let mut t = vec![0u32; (ma.len() + 1) * w];
            for i in (0..ma.len()).rev() {
                for j in (0..mb.len()).rev() {
                    t[i * w + j] = if ma[i] == mb[j] {
                        t[(i + 1) * w + j + 1] + 1
                    } else {
                        t[(i + 1) * w + j].max(t[i * w + j + 1])
                    };
                }
            }
            let (mut i, mut j) = (0, 0);
            while i < ma.len() || j < mb.len() {
                if i < ma.len() && j < mb.len() && ma[i] == mb[j] {
                    out.push(line(" ", "", ma[i]));
                    i += 1;
                    j += 1;
                } else if j < mb.len() && (i == ma.len() || t[i * w + j + 1] >= t[(i + 1) * w + j])
                {
                    out.push(line("+", "add", mb[j]));
                    j += 1;
                } else {
                    out.push(line("\u{2212}", "del", ma[i]));
                    i += 1;
                }
            }
        }
        out.extend(a[a.len() - post..].iter().map(|t| line(" ", "", t)));
        out
    }
}
