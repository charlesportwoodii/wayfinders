//! A small fake DNS server on 127.0.0.1:0. UDP by default, DNS over TLS with `start_tls`.

use std::collections::HashSet;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use hickory_proto::op::{Message, OpCode, ResponseCode};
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
    rcode: Option<ResponseCode>,
    drop_first: bool,
    silent: Arc<AtomicBool>,
    delay_ms: Arc<AtomicU64>,
    task: Option<JoinHandle<()>>,
    conns: Arc<AtomicUsize>,
    kill: tokio::sync::watch::Sender<u64>,
    stall: tokio::sync::watch::Sender<u64>,
}

fn respond(
    answers: &Answers,
    count: &AtomicUsize,
    wrong: bool,
    rcode: Option<ResponseCode>,
    buf: &[u8],
) -> Option<Vec<u8>> {
    let req = Message::from_vec(buf).ok()?;
    count.fetch_add(1, Ordering::SeqCst);
    let mut resp = Message::response(req.metadata.id, OpCode::Query);
    if let Some(code) = rcode {
        resp.metadata.response_code = code;
        resp.add_queries(req.queries.clone());
        return resp.to_vec().ok();
    }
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
            None,
            false,
        )
        .await
    }

    /// Serve UDP, but ignore the first datagram of each query ID.
    pub async fn start_drop_first(answers: Vec<(Name, RecordType, Vec<Record>)>) -> FakeDns {
        Self::launch(
            "127.0.0.1:0".parse().unwrap(),
            Arc::new(answers),
            None,
            Arc::default(),
            false,
            None,
            true,
        )
        .await
    }

    /// Serve UDP replies that all carry `rcode` and no records.
    pub async fn start_rcode(
        answers: Vec<(Name, RecordType, Vec<Record>)>,
        rcode: ResponseCode,
    ) -> FakeDns {
        Self::launch(
            "127.0.0.1:0".parse().unwrap(),
            Arc::new(answers),
            None,
            Arc::default(),
            false,
            Some(rcode),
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
            None,
            false,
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
            None,
            false,
        )
        .await
    }

    /// Serve DNS over TLS with replies that carry the right ID but a different question.
    pub async fn start_tls_wrong_question(
        answers: Vec<(Name, RecordType, Vec<Record>)>,
        tls: Arc<rustls::ServerConfig>,
    ) -> FakeDns {
        Self::launch(
            "127.0.0.1:0".parse().unwrap(),
            Arc::new(answers),
            Some(tls),
            Arc::default(),
            true,
            None,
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
        rcode: Option<ResponseCode>,
        drop_first: bool,
    ) -> FakeDns {
        let conns = Arc::new(AtomicUsize::new(0));
        let silent = Arc::new(AtomicBool::new(false));
        let delay_ms = Arc::new(AtomicU64::new(0));
        let (kill, kill_rx) = tokio::sync::watch::channel(0u64);
        let (stall, stall_rx) = tokio::sync::watch::channel(0u64);
        let (addr, task) = match &tls {
            None => {
                let sock = Arc::new(UdpSocket::bind(bind).await.unwrap());
                let addr = sock.local_addr().unwrap();
                let (a, c, quiet) = (answers.clone(), count.clone(), silent.clone());
                let delay = delay_ms.clone();
                let seen: Mutex<HashSet<u16>> = Mutex::new(HashSet::new());
                let task = tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    loop {
                        match sock.recv_from(&mut buf).await {
                            Ok((n, peer)) => {
                                if quiet.load(Ordering::SeqCst) {
                                    continue;
                                }
                                if drop_first && n >= 2 {
                                    let id = u16::from_be_bytes([buf[0], buf[1]]);
                                    if seen.lock().unwrap().insert(id) {
                                        continue;
                                    }
                                }
                                if let Some(out) = respond(&a, &c, wrong, rcode, &buf[..n]) {
                                    let wait = delay.load(Ordering::SeqCst);
                                    if wait == 0 {
                                        let _ = sock.send_to(&out, peer).await;
                                    } else {
                                        let sock = sock.clone();
                                        tokio::spawn(async move {
                                            tokio::time::sleep(Duration::from_millis(wait)).await;
                                            let _ = sock.send_to(&out, peer).await;
                                        });
                                    }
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
                let (a, c, quiet) = (answers.clone(), count.clone(), silent.clone());
                let conns = conns.clone();
                let task = tokio::spawn(async move {
                    while let Ok((tcp, _)) = listener.accept().await {
                        conns.fetch_add(1, Ordering::SeqCst);
                        let (acceptor, a, c) = (acceptor.clone(), a.clone(), c.clone());
                        let quiet = quiet.clone();
                        let mut kill_rx = kill_rx.clone();
                        kill_rx.mark_unchanged();
                        let mut stall_rx = stall_rx.clone();
                        stall_rx.mark_unchanged();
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
                                    // Hold the connection open and never read or answer again.
                                    _ = stall_rx.changed() => {
                                        std::future::pending::<()>().await;
                                        return;
                                    }
                                };
                                let mut buf = vec![0u8; len as usize];
                                if s.read_exact(&mut buf).await.is_err() {
                                    return;
                                }
                                if quiet.load(Ordering::SeqCst) {
                                    continue;
                                }
                                let Some(out) = respond(&a, &c, wrong, rcode, &buf) else {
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
            rcode,
            drop_first,
            silent,
            delay_ms,
            task: Some(task),
            conns,
            kill,
            stall,
        }
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Number of queries answered so far (health probes count too).
    pub fn query_count(&self) -> usize {
        self.count.load(Ordering::SeqCst)
    }

    /// Stop or resume replying. The socket stays bound, so queries go unanswered.
    pub fn set_silent(&self, silent: bool) {
        self.silent.store(silent, Ordering::SeqCst);
    }

    /// Hold every UDP reply this long before sending it.
    pub fn set_delay(&self, delay: Duration) {
        self.delay_ms
            .store(delay.as_millis() as u64, Ordering::SeqCst);
    }

    /// Number of TCP connections accepted so far (DNS over TLS only).
    pub fn connection_count(&self) -> usize {
        self.conns.load(Ordering::SeqCst)
    }

    /// Close every open client connection; the listener keeps accepting.
    pub fn close_connections(&self) {
        self.kill.send_modify(|v| *v += 1);
    }

    /// Every open connection stays open but goes deaf, as on a path that stopped carrying
    /// packets. New connections are served as usual.
    pub fn stall_connections(&self) {
        self.stall.send_modify(|v| *v += 1);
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
            self.rcode,
            self.drop_first,
        )
        .await;
        self.task = again.task;
        self.silent = again.silent;
        self.delay_ms = again.delay_ms;
        self.conns = again.conns;
        self.kill = again.kill;
        self.stall = again.stall;
    }
}
