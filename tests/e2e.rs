//! End-to-end: two full nodes (`NodeRuntime::start`) on one Consul, driven through the real UI
//! over HTTPS and queried on every DNS transport. With `WAYFINDER_CONSUL_BIN` set, a real
//! `consul agent -dev` replaces the fake.

#[path = "support/e2e/mod.rs"]
mod e2e;
// Shared with the integration target, which uses the rest of its methods
#[allow(dead_code)]
#[path = "support/fake_acme/mod.rs"]
mod fake_acme;
// Shared with the integration target, which uses the rest of its methods
#[allow(dead_code)]
#[path = "support/fake_cloudflare/mod.rs"]
mod fake_cloudflare;
#[path = "support/fake_consul/mod.rs"]
mod fake_consul;
#[path = "support/test_dir.rs"]
mod test_dir;

use std::net::Ipv4Addr;
use std::time::Duration;

use e2e::{
    Consul, Node, Transport, ask, dot_leaf, hidden, start_acme_node, start_node,
    wait_all_transports, wait_for,
};
use fake_acme::FakeAcme;
use fake_cloudflare::FakeCloudflare;
use tokio::time::Instant;

/// How long an edit on one node may take to be served by the other.
const PROPAGATION: Duration = Duration::from_secs(2);
const CONFLICT_TEXT: &str = "This zone changed on another node while you were editing";

async fn two_nodes(consul: &Consul) -> (Node, Node) {
    let a = start_node("node-a.example.test", consul.url()).await;
    let b = start_node("node-b.example.test", consul.url()).await;
    (a, b)
}

// ---------------------------------------------------------------- Tests

#[tokio::test]
async fn e2e_edit_on_a_answers_on_b() {
    let consul = Consul::start().await;
    let (a, b) = two_nodes(&consul).await;

    a.ui.create_zone().await;
    a.ui.add_a("grafana", "192.0.2.50").await;
    let ip = Ipv4Addr::new(192, 0, 2, 50);
    // Every transport on B, then on A itself, within the 2 s budget (time starts at the save).
    wait_all_transports(&b, "grafana.example.test.", ip, PROPAGATION).await;
    wait_all_transports(&a, "grafana.example.test.", ip, PROPAGATION).await;

    // A second edit, so the check is not only about a first load.
    a.ui.add_a("loki", "192.0.2.51").await;
    wait_all_transports(
        &b,
        "loki.example.test.",
        Ipv4Addr::new(192, 0, 2, 51),
        PROPAGATION,
    )
    .await;

    a.running.shutdown().await;
    b.running.shutdown().await;
}

#[tokio::test]
async fn e2e_consul_down_both_keep_answering() {
    let mut consul = Consul::start().await;
    let (a, b) = two_nodes(&consul).await;

    a.ui.create_zone().await;
    a.ui.add_a("grafana", "192.0.2.50").await;
    let ip = Ipv4Addr::new(192, 0, 2, 50);
    wait_all_transports(&a, "grafana.example.test.", ip, PROPAGATION).await;
    wait_all_transports(&b, "grafana.example.test.", ip, PROPAGATION).await;

    consul.stop();

    // Both UIs report Consul as unreachable once the change feed fails.
    for node in [&a, &b] {
        let end = Instant::now() + Duration::from_secs(15);
        loop {
            let status = node.ui.page("/status").await;
            if status.contains("Consul unreachable") {
                break;
            }
            assert!(
                Instant::now() < end,
                "status never showed Consul unreachable"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
    // DNS keeps answering the record synced before.
    for node in [&a, &b] {
        for t in [Transport::Udp, Transport::Tcp] {
            let got = ask(node, t, "grafana.example.test.").await;
            assert_eq!(got, Some(ip), "{t:?} after Consul stopped");
        }
    }

    a.running.shutdown().await;
    b.running.shutdown().await;
}

#[tokio::test]
async fn e2e_conflicting_edits_one_wins_other_told() {
    let consul = Consul::start().await;
    let (a, b) = two_nodes(&consul).await;

    a.ui.create_zone().await;
    a.ui.add_a("www", "192.0.2.10").await;
    let start = Ipv4Addr::new(192, 0, 2, 10);
    wait_all_transports(&b, "www.example.test.", start, PROPAGATION).await;

    // Both edit forms are rendered from the same version of the zone.
    let (i, form_a) = a.ui.find_record("www").await;
    let (j, form_b) = b.ui.find_record("www").await;
    assert_eq!(i, j);
    assert!(form_a.contains("192.0.2.10") && form_b.contains("192.0.2.10"));
    let index = hidden(&form_a, "index");
    assert_eq!(
        hidden(&form_b, "index"),
        index,
        "same ModifyIndex on both nodes"
    );

    let (ra, rb) = tokio::join!(
        a.ui.edit_a(i, &index, "192.0.2.77"),
        b.ui.edit_a(i, &index, "192.0.2.88"),
    );
    let (sa, sb) = (ra.status().as_u16(), rb.status().as_u16());
    let (winner, loser, loser_resp, win_ip, lose_ip) = match (sa, sb) {
        (303, 409) => ("A", "B", rb, "192.0.2.77", "192.0.2.88"),
        (409, 303) => ("B", "A", ra, "192.0.2.88", "192.0.2.77"),
        other => panic!("exactly one edit must save and the other conflict, got {other:?}"),
    };
    let page = loser_resp.text().await.unwrap();
    assert!(
        page.contains(CONFLICT_TEXT),
        "node {loser} must show the conflict: {page}"
    );
    assert!(page.contains("Nothing was overwritten"));

    // Both nodes converge on the winner's value, and the loser's value is not served.
    let want: Ipv4Addr = win_ip.parse().unwrap();
    for node in [&a, &b] {
        let deadline = Instant::now() + PROPAGATION;
        wait_for(node, Transport::Udp, "www.example.test.", want, deadline).await;
    }
    for node in [&a, &b] {
        let got = ask(node, Transport::Udp, "www.example.test.").await;
        assert_eq!(got, Some(want), "winner was node {winner}, not {lose_ip}");
    }

    a.running.shutdown().await;
    b.running.shutdown().await;
}

#[tokio::test]
async fn two_nodes_share_one_issued_certificate() {
    let consul = Consul::start().await;
    let cloudflare = FakeCloudflare::start(&["example.test"]).await;
    let acme = FakeAcme::start(cloudflare.txt_lookup()).await;
    let a = start_acme_node("node-a.example.test", consul.url(), &acme, &cloudflare).await;
    let b = start_acme_node("node-b.example.test", consul.url(), &acme, &cloudflare).await;

    let deadline = Instant::now() + Duration::from_secs(30);
    let leaf = loop {
        let la = dot_leaf(&a, &acme.ca_der()).await;
        let lb = dot_leaf(&b, &acme.ca_der()).await;
        if let (Some(la), Some(lb)) = (la, lb)
            && la == lb
        {
            break la;
        }
        assert!(
            Instant::now() < deadline,
            "both nodes never served one issued certificate"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    assert!(!leaf.is_empty());
    assert_eq!(acme.orders(), 1);
    assert!(cloudflare.records().is_empty());

    a.running.shutdown().await;
    b.running.shutdown().await;
}

#[tokio::test]
async fn token_from_ui_adds_override_that_resolves() {
    let consul = Consul::start().await;
    let a = start_node("node-a.example.test", consul.url()).await;

    let resp =
        a.ui.post(
            "/tokens",
            &[
                ("action", "mint"),
                ("name", "agent"),
                ("overrides", "write"),
                ("zones", "none"),
            ],
        )
        .await;
    assert_eq!(resp.status().as_u16(), 200);
    let page = resp.text().await.unwrap();
    let start = page.find("wf_").expect("the minted token is shown");
    let token: String = page[start..]
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();

    let resp =
        a.ui.http
            .post(a.ui.url("/api/v1/overrides/dns_records"))
            .bearer_auth(&token)
            .json(&serde_json::json!({"name": "agent.example.test", "content": "192.0.2.50"}))
            .send()
            .await
            .unwrap();
    assert_eq!(
        resp.status().as_u16(),
        200,
        "{}",
        resp.text().await.unwrap()
    );

    let ip = Ipv4Addr::new(192, 0, 2, 50);
    wait_for(
        &a,
        Transport::Udp,
        "agent.example.test.",
        ip,
        Instant::now() + PROPAGATION,
    )
    .await;

    let metrics = a.ui.http.get(a.ui.url("/metrics")).send().await.unwrap();
    assert_eq!(metrics.status().as_u16(), 200);
    let text = metrics.text().await.unwrap();
    assert!(
        text.contains(
            "wayfinder_api_requests_total{route=\"/api/v1/overrides/dns_records\",status=\"200\"} 1"
        ),
        "{text}"
    );
    let line = text
        .lines()
        .find(|l| {
            l.starts_with(
                "wayfinder_dns_queries_total{listener=\"udp\",step=\"override\",rcode=\"NOERROR\"}",
            )
        })
        .expect("override queries are counted");
    let n: f64 = line.rsplit(' ').next().unwrap().parse().unwrap();
    assert!(n >= 1.0, "{line}");

    a.running.shutdown().await;
}
