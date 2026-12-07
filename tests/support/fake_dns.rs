//! A small fake DNS server on 127.0.0.1:0. UDP by default, DNS over TLS with `start_tls`.

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use hickory_proto::op::{Message, OpCode};
use hickory_proto::rr::{Name, Record, RecordType};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, UdpSocket};
use tokio::task::JoinHandle;
use tokio_rustls::TlsAcceptor;

type Answers = Arc<Vec<(Name, RecordType, Vec<Record>)>>;

pub struct FakeDns {
    addr: SocketAddr,
    answers: Answers,
    count: Arc<AtomicUsize>,
    tls: Option<Arc<rustls::ServerConfig>>,
    wrong_question: bool,
    task: Option<JoinHandle<()>>,
    conns: Arc<AtomicUsize>,
    kill: tokio::sync::watch::Sender<u64>,
}

fn respond(answers: &Answers, count: &AtomicUsize, wrong: bool, buf: &[u8]) -> Option<Vec<u8>> {
    let req = Message::from_vec(buf).ok()?;
    count.fetch_add(1, Ordering::SeqCst);
    let mut resp = Message::response(req.metadata.id, OpCode::Query);
    resp.metadata.recursion_desired = req.metadata.recursion_desired;
    resp.metadata.recursion_available = true;
    for q in &req.queries {
        for (name, rtype, records) in answers.iter() {
            if name == q.name() && *rtype == q.query_type() {
                resp.add_answers(records.clone());
            }
        }
    }
    if wrong {
        // Right ID, different question.
        resp.add_query(hickory_proto::op::Query::query(
            Name::from_ascii("other.example.test.").unwrap(),
            RecordType::A,
        ));
    } else {
        resp.add_queries(req.queries.clone());
    }
    resp.to_vec().ok()
}

impl FakeDns {
    /// Serve over UDP.
    pub async fn start(answers: Vec<(Name, RecordType, Vec<Record>)>) -> FakeDns {
        Self::launch(
            "127.0.0.1:0".parse().unwrap(),
            Arc::new(answers),
            None,
            Arc::default(),
            false,
        )
        .await
    }

    /// Serve UDP replies that carry the right ID but a different question.
    pub async fn start_wrong_question(answers: Vec<(Name, RecordType, Vec<Record>)>) -> FakeDns {
        Self::launch(
            "127.0.0.1:0".parse().unwrap(),
            Arc::new(answers),
            None,
            Arc::default(),
            true,
        )
        .await
    }

    /// Serve DNS over TLS (TCP) with the given server config.
    pub async fn start_tls(
        answers: Vec<(Name, RecordType, Vec<Record>)>,
        tls: Arc<rustls::ServerConfig>,
    ) -> FakeDns {
        Self::launch(
            "127.0.0.1:0".parse().unwrap(),
            Arc::new(answers),
            Some(tls),
            Arc::default(),
            false,
        )
        .await
    }

    async fn launch(
        bind: SocketAddr,
        answers: Answers,
        tls: Option<Arc<rustls::ServerConfig>>,
        count: Arc<AtomicUsize>,
        wrong: bool,
    ) -> FakeDns {
        let conns = Arc::new(AtomicUsize::new(0));
        let (kill, kill_rx) = tokio::sync::watch::channel(0u64);
        let (addr, task) = match &tls {
            None => {
                let sock = UdpSocket::bind(bind).await.unwrap();
                let addr = sock.local_addr().unwrap();
                let (a, c) = (answers.clone(), count.clone());
                let task = tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    loop {
                        match sock.recv_from(&mut buf).await {
                            Ok((n, peer)) => {
                                if let Some(out) = respond(&a, &c, wrong, &buf[..n]) {
                                    let _ = sock.send_to(&out, peer).await;
                                }
                            }
                            // Windows: a send to a closed client port reports ICMP unreachable on
                            // the next recv. Not fatal for the server.
                            Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => continue,
                            Err(_) => break,
                        }
                    }
                });
                (addr, task)
            }
            Some(cfg) => {
                let listener = TcpListener::bind(bind).await.unwrap();
                let addr = listener.local_addr().unwrap();
                let acceptor = TlsAcceptor::from(cfg.clone());
                let (a, c) = (answers.clone(), count.clone());
                let conns = conns.clone();
                let task = tokio::spawn(async move {
                    while let Ok((tcp, _)) = listener.accept().await {
                        conns.fetch_add(1, Ordering::SeqCst);
                        let (acceptor, a, c) = (acceptor.clone(), a.clone(), c.clone());
                        let mut kill_rx = kill_rx.clone();
                        kill_rx.mark_unchanged();
                        tokio::spawn(async move {
                            let Ok(mut s) = acceptor.accept(tcp).await else {
                                return;
                            };
                            loop {
                                let len = tokio::select! {
                                    r = s.read_u16() => match r {
                                        Ok(len) => len,
                                        Err(_) => return,
                                    },
                                    _ = kill_rx.changed() => return,
                                };
                                let mut buf = vec![0u8; len as usize];
                                if s.read_exact(&mut buf).await.is_err() {
                                    return;
                                }
                                let Some(out) = respond(&a, &c, wrong, &buf) else {
                                    return;
                                };
                                if s.write_u16(out.len() as u16).await.is_err()
                                    || s.write_all(&out).await.is_err()
                                {
                                    return;
                                }
                            }
                        });
                    }
                });
                (addr, task)
            }
        };
        FakeDns {
            addr,
            answers,
            count,
            tls,
            wrong_question: wrong,
            task: Some(task),
            conns,
            kill,
        }
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Number of queries answered so far (health probes count too).
    pub fn query_count(&self) -> usize {
        self.count.load(Ordering::SeqCst)
    }

    /// Number of TCP connections accepted so far (DNS over TLS only).
    pub fn connection_count(&self) -> usize {
        self.conns.load(Ordering::SeqCst)
    }

    /// Close every open client connection; the listener keeps accepting.
    pub fn close_connections(&self) {
        self.kill.send_modify(|v| *v += 1);
    }

    /// Stop serving and release the socket.
    pub async fn stop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
            let _ = task.await;
        }
    }

    /// Serve again on the same address, keeping the query counter.
    pub async fn start_again(&mut self) {
        self.stop().await;
        let again = Self::launch(
            self.addr,
            self.answers.clone(),
            self.tls.clone(),
            self.count.clone(),
            self.wrong_question,
        )
        .await;
        self.task = again.task;
        self.conns = again.conns;
        self.kill = again.kill;
    }
}
