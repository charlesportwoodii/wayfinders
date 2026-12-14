use std::net::{Ipv4Addr, SocketAddr};

use hickory_proto::rr::rdata::A;
use hickory_proto::rr::{Name, RData, Record, RecordType};

/// One A record set for `FakeDns::start`.
pub fn a_record(name: &str, ip: Ipv4Addr) -> (Name, RecordType, Vec<Record>) {
    let n = Name::from_ascii(name).unwrap();
    (
        n.clone(),
        RecordType::A,
        vec![Record::from_rdata(n, 60, RData::A(A(ip)))],
    )
}

/// An address nothing listens on: a UDP port that was bound and then closed.
pub fn closed_udp_port() -> SocketAddr {
    std::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .local_addr()
        .unwrap()
}
