use std::net::SocketAddr;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::Duration;

use hickory_proto::op::{Edns, Message, Query, ResponseCode};
use hickory_proto::rr::{Name, RecordType};
use tokio::net::UdpSocket;

use super::{Diff, Failure, Report};

pub struct Comparer;

impl Comparer {
    /// The record types every name is asked for.
    pub const TYPES: [RecordType; 5] = [
        RecordType::A,
        RecordType::AAAA,
        RecordType::CNAME,
        RecordType::TXT,
        RecordType::MX,
    ];

    /// Time to wait for one reply.
    const REPLY_TIMEOUT: Duration = Duration::from_secs(3);
    /// How many times a question is sent.
    const ATTEMPTS: usize = 2;
    /// EDNS size we offer, so long answers do not need TCP.
    const EDNS_SIZE: u16 = 1232;

    /// Ask both servers every name for every type in `TYPES`. Questions answered differently are
    /// diffs; questions a server did not answer are failures, never "equal".
    pub async fn compare(a: SocketAddr, b: SocketAddr, names: &[String]) -> Report {
        let mut report = Report::default();
        for name in names {
            let Ok(parsed) = Name::from_ascii(name) else {
                continue;
            };
            for rtype in Self::TYPES {
                let (left, right) = tokio::join!(
                    Self::lookup(a, &parsed, rtype),
                    Self::lookup(b, &parsed, rtype)
                );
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
    async fn lookup(
        server: SocketAddr,
        name: &Name,
        rtype: RecordType,
    ) -> Result<Vec<String>, String> {
        Self::exchange(server, name, rtype)
            .await
            .map(|reply| Self::describe(&reply))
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

    async fn exchange(
        server: SocketAddr,
        name: &Name,
        rtype: RecordType,
    ) -> Result<Message, String> {
        let bind: SocketAddr = if server.is_ipv4() {
            ([0, 0, 0, 0], 0).into()
        } else {
            ([0u16; 8], 0).into()
        };
        let sock = UdpSocket::bind(bind).await.map_err(|e| e.to_string())?;
        sock.connect(server).await.map_err(|e| e.to_string())?;

        let mut query = Message::query();
        query.metadata.id = Self::next_id();
        query.metadata.recursion_desired = true;
        query.add_query(Query::query(name.clone(), rtype));
        let mut edns = Edns::new();
        edns.set_max_payload(Self::EDNS_SIZE);
        query.set_edns(edns);
        let wire = query.to_vec().map_err(|e| e.to_string())?;

        let mut buf = vec![0u8; usize::from(u16::MAX)];
        for _ in 0..Self::ATTEMPTS {
            sock.send(&wire).await.map_err(|e| e.to_string())?;
            let waited = tokio::time::timeout(Self::REPLY_TIMEOUT, async {
                loop {
                    let n = sock.recv(&mut buf).await.map_err(|e| e.to_string())?;
                    match Message::from_vec(&buf[..n]) {
                        Ok(m) if m.metadata.id == query.metadata.id => return Ok(m),
                        // Not our reply
                        _ => continue,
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
    fn next_id() -> u16 {
        static NEXT: AtomicU16 = AtomicU16::new(1);
        NEXT.fetch_add(1, Ordering::Relaxed)
    }
}
