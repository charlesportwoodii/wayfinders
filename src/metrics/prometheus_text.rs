use std::fmt::Write;

use super::{Metric, NodeMetrics};

/// Renders metrics in the Prometheus text format, version 0.0.4.
pub struct PrometheusText;

impl PrometheusText {
    pub const CONTENT_TYPE: &'static str = "text/plain; version=0.0.4; charset=utf-8";

    /// Every family once, with the series of every node under it. A node given a name gets a
    /// `node` label first on each of its series.
    pub fn render(nodes: &[(Option<&str>, &NodeMetrics)]) -> String {
        let mut out = String::new();
        for m in Metric::ALL {
            let mut lines = String::new();
            for (node, metrics) in nodes {
                let Some(fam) = metrics.families.iter().find(|f| f.name == m.short()) else {
                    continue;
                };
                for s in &fam.samples {
                    let mut labels: Vec<(&str, &str)> = Vec::with_capacity(s.labels.len() + 1);
                    // A series that names its node already keeps that label as it is.
                    if let Some(n) = node
                        && !s.labels.iter().any(|(k, _)| k == "node")
                    {
                        labels.push(("node", n));
                    }
                    labels.extend(s.labels.iter().map(|(k, v)| (k.as_str(), v.as_str())));
                    let _ = write!(lines, "{}{}", m.name(), s.suffix);
                    if !labels.is_empty() {
                        lines.push('{');
                        for (i, (k, v)) in labels.iter().enumerate() {
                            if i > 0 {
                                lines.push(',');
                            }
                            let _ = write!(lines, "{k}=\"{}\"", Self::escape(v));
                        }
                        lines.push('}');
                    }
                    let _ = writeln!(lines, " {}", Self::number(s.value));
                }
            }
            if !lines.is_empty() {
                let _ = writeln!(out, "# HELP {} {}", m.name(), m.help());
                let _ = writeln!(out, "# TYPE {} {}", m.name(), m.kind());
                out.push_str(&lines);
            }
        }
        out
    }

    /// A label value with `\`, `"` and line breaks escaped.
    pub fn escape(v: &str) -> String {
        v.replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n")
    }

    fn number(v: f64) -> String {
        if v.is_nan() {
            return "NaN".into();
        }
        if v.is_infinite() {
            return if v > 0.0 { "+Inf" } else { "-Inf" }.into();
        }
        if v.is_finite() && v.fract() == 0.0 && v.abs() < 1e15 {
            format!("{}", v as i64)
        } else {
            format!("{v}")
        }
    }
}
