use std::net::Ipv4Addr;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use tokio::time::Instant;
use url::Url;

use crate::fake_consul::FakeConsul;

pub enum Consul {
    Fake(FakeConsul),
    Real { child: Child, url: Url },
}

fn free_port() -> u16 {
    std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

impl Consul {
    pub async fn start() -> Consul {
        let Ok(bin) = std::env::var("WAYFINDER_CONSUL_BIN") else {
            return Consul::Fake(FakeConsul::start().await);
        };
        let http = free_port();
        let child = Command::new(bin)
            .args([
                "agent",
                "-dev",
                "-bind=127.0.0.1",
                "-client=127.0.0.1",
                "-node=wayfinder-e2e",
                "-dns-port=-1",
                "-https-port=-1",
                "-grpc-port=-1",
                "-grpc-tls-port=-1",
            ])
            .arg(format!("-http-port={http}"))
            .arg(format!("-server-port={}", free_port()))
            .arg(format!("-serf-lan-port={}", free_port()))
            .arg(format!("-serf-wan-port={}", free_port()))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("cannot start the consul binary");
        let url = Url::parse(&format!("http://127.0.0.1:{http}")).unwrap();
        let consul = Consul::Real {
            child,
            url: url.clone(),
        };
        // Wait until a leader is elected.
        let probe = reqwest::Client::new();
        let end = Instant::now() + Duration::from_secs(30);
        loop {
            if let Ok(r) = probe.get(format!("{url}v1/status/leader")).send().await
                && let Ok(t) = r.text().await
                && t.contains(':')
            {
                break;
            }
            assert!(Instant::now() < end, "consul did not become ready");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        consul
    }

    pub fn url(&self) -> Url {
        match self {
            Consul::Fake(f) => f.url(),
            Consul::Real { url, .. } => url.clone(),
        }
    }

    pub fn stop(&mut self) {
        match self {
            Consul::Fake(f) => f.stop(),
            Consul::Real { child, .. } => {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }
}

impl Drop for Consul {
    fn drop(&mut self) {
        self.stop();
    }
}
