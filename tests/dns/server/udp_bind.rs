use std::net::{Ipv4Addr, SocketAddr};

use tokio::net::UdpSocket;
use wayfinder::dns::UdpBind;

#[tokio::test]
async fn listener_socket_gets_a_larger_receive_buffer_than_the_default() {
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
    let plain = UdpSocket::bind(addr).await.unwrap();
    let ours = UdpBind::open(addr).unwrap();

    let default = UdpBind::granted(&plain).unwrap();
    let granted = UdpBind::granted(&ours).unwrap();
    assert!(
        granted > default,
        "granted {granted} is not above the default {default}"
    );
}

#[tokio::test]
async fn listener_socket_answers_on_its_bound_port() {
    let ours = UdpBind::open(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).unwrap();
    let to = ours.local_addr().unwrap();
    assert_ne!(to.port(), 0);

    let client = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    client.send_to(b"ping", to).await.unwrap();
    let mut buf = [0u8; 16];
    let (n, from) = ours.recv_from(&mut buf).await.unwrap();
    assert_eq!(&buf[..n], b"ping");
    assert_eq!(from, client.local_addr().unwrap());
}
