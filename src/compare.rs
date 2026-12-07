//! `wayfinder compare`: ask two DNS servers the same questions and report where they differ.
//!
//! Used at cutover, with the old server on one address and wayfinder on the other. Answers are
//! compared as sorted record sets; TTLs and header flags are ignored.

use std::net::SocketAddr;
use std::path::Path;
use std::time::Duration;

use hickory_proto::op::{Edns, Message, Query, ResponseCode};
use hickory_proto::rr::{Name, RecordType};
use tokio::net::UdpSocket;

/// The record types every name is asked for.
pub const TYPES: [RecordType; 5] = [
    RecordType::A,
    RecordType::AAAA,
    RecordType::CNAME,
    RecordType::TXT,
    RecordType::MX,
];

/// Time to wait for one reply, and how many times a question is sent.
const REPLY_TIMEOUT: Duration = Duration::from_secs(3);
const ATTEMPTS: usize = 2;
/// EDNS size we offer, so long answers do not need TCP.
const EDNS_SIZE: u16 = 1232;

/// One question the two servers answer differently. `a` and `b` are sorted lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diff {
    pub name: String,
    pub rtype: RecordType,
    pub a: Vec<String>,
    pub b: Vec<String>,
}

impl Diff {
    /// Plain text for one difference.
    pub fn render(&self) -> String {
        let mut out = format!("{} {}\n", self.name, self.rtype);
        for (label, lines) in [("a", &self.a), ("b", &self.b)] {
            if lines.is_empty() {
                out.push_str(&format!("  {label}: (no records)\n"));
            }
            for line in lines {
                out.push_str(&format!("  {label}: {line}\n"));
            }
        }
        out
    }
}

/// A question one of the servers could not answer (no reply, or a socket error).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub name: String,
    pub rtype: RecordType,
    /// `a` or `b`.
    pub server: &'static str,
    pub error: String,
}

impl Failure {
    pub fn render(&self) -> String {
        format!(
            "{} {}: server {}: {}",
            self.name, self.rtype, self.server, self.error
        )
    }
}

/// What a comparison found. It is clean only when both lists are empty.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    pub diffs: Vec<Diff>,
    pub failures: Vec<Failure>,
}

impl Report {
    pub fn is_clean(&self) -> bool {
        self.diffs.is_empty() && self.failures.is_empty()
    }
}

/// Names from a file: one per line, blank lines and `#` comments skipped. Each name is returned
/// as a fully qualified name with the trailing dot.
pub fn read_names(path: &Path) -> Result<Vec<String>, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read `{}`: {e}", path.display()))?;
    let mut names = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let name = Name::from_ascii(line)
            .map_err(|e| format!("{}:{}: bad name `{line}`: {e}", path.display(), i + 1))?;
        let mut fqdn = name.to_ascii();
        if !fqdn.ends_with('.') {
            fqdn.push('.');
        }
        names.push(fqdn);
    }
    Ok(names)
}

/// Ask both servers every name for every type in `TYPES`. Questions answered differently are
/// diffs; questions a server did not answer are failures, never "equal".
pub async fn compare(a: SocketAddr, b: SocketAddr, names: &[String]) -> Report {
    let mut report = Report::default();
    for name in names {
        let Ok(parsed) = Name::from_ascii(name) else {
            continue;
        };
        for rtype in TYPES {
            let (left, right) = tokio::join!(lookup(a, &parsed, rtype), lookup(b, &parsed, rtype));
            match (left, right) {
                (Ok(left), Ok(right)) => {
                    if left != right {
                        report.diffs.push(Diff {
                            name: name.clone(),
                            rtype,
                            a: left,
                            b: right,
                        });
                    }
                }
                (left, right) => {
                    for (server, result) in [("a", left), ("b", right)] {
                        if let Err(error) = result {
                            report.failures.push(Failure {
                                name: name.clone(),
                                rtype,
                                server,
                                error,
                            });
                        }
                    }
                }
            }
        }
    }
    report
}

/// The answer as sorted lines, or why the server did not answer.
async fn lookup(server: SocketAddr, name: &Name, rtype: RecordType) -> Result<Vec<String>, String> {
    exchange(server, name, rtype)
        .await
        .map(|reply| describe(&reply))
}

fn describe(reply: &Message) -> Vec<String> {
    let mut lines: Vec<String> = reply
        .answers
        .iter()
        .map(|r| {
            format!(
                "{} {} {}",
                r.name.to_ascii().to_ascii_lowercase(),
                r.data.record_type(),
                r.data
            )
        })
        .collect();
    lines.sort();
    lines.dedup();
    if reply.metadata.response_code != ResponseCode::NoError {
        lines.insert(0, format!("rcode {}", reply.metadata.response_code));
    }
    lines
}

async fn exchange(server: SocketAddr, name: &Name, rtype: RecordType) -> Result<Message, String> {
    let bind: SocketAddr = if server.is_ipv4() {
        ([0, 0, 0, 0], 0).into()
    } else {
        ([0u16; 8], 0).into()
    };
    let sock = UdpSocket::bind(bind).await.map_err(|e| e.to_string())?;
    sock.connect(server).await.map_err(|e| e.to_string())?;

    let mut query = Message::query();
    query.metadata.id = id();
    query.metadata.recursion_desired = true;
    query.add_query(Query::query(name.clone(), rtype));
    let mut edns = Edns::new();
    edns.set_max_payload(EDNS_SIZE);
    query.set_edns(edns);
    let wire = query.to_vec().map_err(|e| e.to_string())?;

    let mut buf = vec![0u8; usize::from(u16::MAX)];
    for _ in 0..ATTEMPTS {
        sock.send(&wire).await.map_err(|e| e.to_string())?;
        let waited = tokio::time::timeout(REPLY_TIMEOUT, async {
            loop {
                let n = sock.recv(&mut buf).await.map_err(|e| e.to_string())?;
                match Message::from_vec(&buf[..n]) {
                    Ok(m) if m.metadata.id == query.metadata.id => return Ok(m),
                    _ => continue, // not our reply
                }
            }
        })
        .await;
        match waited {
            Ok(result) => return result,
            Err(_) => continue,
        }
    }
    Err("no reply".into())
}

/// A query id that differs between calls. It only has to match the reply, not be secret.
fn id() -> u16 {
    use std::sync::atomic::{AtomicU16, Ordering};
    static NEXT: AtomicU16 = AtomicU16::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}
