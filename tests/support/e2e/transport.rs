use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use futures_util::StreamExt;
use hickory_proto::op::{Message, Query};
use hickory_proto::rr::{Name, RData, RecordType};
use hickory_server::net::h3::H3ClientStream;
use hickory_server::net::quic::QuicClientStream;
use hickory_server::net::xfer::DnsRequestSender;
use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, RootCertStore};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket};
use tokio::time::Instant;
use tokio_rustls::TlsConnector;
use wayfinder::config::ListenerKind;

use super::Node;
use super::node::addr_of;

const POLL: Duration = Duration::from_millis(25);

#[derive(Clone, Copy, Debug)]
pub enum Transport {
    Udp,
    Tcp,
    Dot,
    Doq,
    Doh,
    DohH3,
}

pub const ALL: [Transport; 6] = [
    Transport::Udp,
    Transport::Tcp,
    Transport::Dot,
    Transport::Doq,
    Transport::Doh,
    Transport::DohH3,
];

fn query(name: &str) -> Message {
    let mut m = Message::query();
    // DoQ and DoH need id 0
    m.metadata.id = 0;
    m.metadata.recursion_desired = true;
    m.add_query(Query::query(Name::from_ascii(name).unwrap(), RecordType::A));
    m
}

fn client_config(der: &CertificateDer<'static>) -> ClientConfig {
    let mut roots = RootCertStore::empty();
    roots.add(der.clone()).unwrap();
    ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth()
}

async fn framed_exchange<S: AsyncReadExt + AsyncWriteExt + Unpin>(
    s: &mut S,
    m: &Message,
) -> Message {
    let bytes = m.to_vec().unwrap();
    s.write_all(&(bytes.len() as u16).to_be_bytes())
        .await
        .unwrap();
    s.write_all(&bytes).await.unwrap();
    s.flush().await.unwrap();
    let mut len = [0u8; 2];
    s.read_exact(&mut len).await.unwrap();
    let mut buf = vec![0u8; u16::from_be_bytes(len) as usize];
    s.read_exact(&mut buf).await.unwrap();
    Message::from_vec(&buf).unwrap()
}

/// One query on one transport; the first A answer, or `None` when there is none.
pub async fn ask(node: &Node, t: Transport, name: &str) -> Option<Ipv4Addr> {
    let q = query(name);
    let reply = match t {
        Transport::Udp => {
            let sock = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
            sock.send_to(
                &q.to_vec().unwrap(),
                addr_of(&node.running, ListenerKind::Udp),
            )
            .await
            .unwrap();
            let mut buf = vec![0u8; 4096];
            let (n, _) = sock.recv_from(&mut buf).await.unwrap();
            Message::from_vec(&buf[..n]).unwrap()
        }
        Transport::Tcp => {
            let mut tcp = TcpStream::connect(addr_of(&node.running, ListenerKind::Tcp))
                .await
                .unwrap();
            framed_exchange(&mut tcp, &q).await
        }
        Transport::Dot => {
            let tcp = TcpStream::connect(addr_of(&node.running, ListenerKind::Dot))
                .await
                .unwrap();
            let mut tls = TlsConnector::from(Arc::new(client_config(&node.der)))
                .connect(ServerName::try_from("localhost").unwrap(), tcp)
                .await
                .unwrap();
            framed_exchange(&mut tls, &q).await
        }
        Transport::Doq => {
            let mut stream = QuicClientStream::builder()
                .crypto_config(client_config(&node.der))
                .build(
                    addr_of(&node.running, ListenerKind::Doq),
                    Arc::from("localhost"),
                )
                .await
                .unwrap();
            stream
                .send_message(q.into())
                .next()
                .await
                .unwrap()
                .unwrap()
                .into()
        }
        Transport::DohH3 => {
            let mut stream = H3ClientStream::builder()
                .crypto_config(client_config(&node.der))
                .build(
                    addr_of(&node.running, ListenerKind::DohH3),
                    Arc::from("localhost"),
                    Arc::from("/dns-query"),
                )
                .await
                .unwrap();
            stream
                .send_message(q.into())
                .next()
                .await
                .unwrap()
                .unwrap()
                .into()
        }
        Transport::Doh => {
            let enc = URL_SAFE_NO_PAD.encode(q.to_vec().unwrap());
            let resp = node
                .ui
                .http
                .get(node.ui.url(&format!("/dns-query?dns={enc}")))
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status(), 200, "DoH status");
            Message::from_vec(&resp.bytes().await.unwrap()).unwrap()
        }
    };
    reply.answers.iter().find_map(|r| match &r.data {
        RData::A(a) => Some(a.0),
        _ => None,
    })
}

/// Poll until `node` answers `name` with `want` on transport `t`, or `deadline` passes.
pub async fn wait_for(node: &Node, t: Transport, name: &str, want: Ipv4Addr, deadline: Instant) {
    let mut last = None;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if let Ok(got) = tokio::time::timeout(left, ask(node, t, name)).await {
            if got == Some(want) {
                return;
            }
            last = got;
        }
        assert!(
            Instant::now() < deadline,
            "{t:?} did not answer {name} with {want} in time (last answer: {last:?})"
        );
        tokio::time::sleep(POLL).await;
    }
}

pub async fn wait_all_transports(node: &Node, name: &str, want: Ipv4Addr, within: Duration) {
    let deadline = Instant::now() + within;
    for t in ALL {
        wait_for(node, t, name, want, deadline).await;
    }
}
