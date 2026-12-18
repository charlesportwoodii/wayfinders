mod cluster_view;
mod node_gauges;
mod process_stats;
mod prometheus_text;

use crate::support;

use std::time::Duration;

use hickory_proto::op::ResponseCode;
use hickory_proto::rr::Name;
use wayfinder::metrics::labels::{ListenerLabel, StepLabel, UpstreamResult};
use wayfinder::metrics::{Metric, MetricsRegistry};

fn zone(n: &str) -> Name {
    Name::from_ascii(n).unwrap()
}

#[test]
fn query_counts_by_listener_step_and_rcode() {
    let m = MetricsRegistry::new_shared();
    m.query(
        ListenerLabel::Udp,
        StepLabel::Zone,
        ResponseCode::NXDomain,
        Duration::from_micros(300),
    );
    m.query(
        ListenerLabel::Udp,
        StepLabel::Zone,
        ResponseCode::NXDomain,
        Duration::from_millis(3),
    );
    let s = m.snapshot();
    assert_eq!(
        s.value(
            "dns_queries_total",
            &[("listener", "udp"), ("step", "zone"), ("rcode", "NXDOMAIN")]
        ),
        Some(2.0)
    );
    assert_eq!(
        s.value(
            "dns_queries_total",
            &[("listener", "tcp"), ("step", "zone"), ("rcode", "NXDOMAIN")]
        ),
        Some(0.0)
    );
    assert_eq!(
        s.value("build_info", &[("version", env!("CARGO_PKG_VERSION"))]),
        Some(1.0)
    );
}

#[test]
fn relabel_keeps_counts_for_unchanged_zone() {
    let m = MetricsRegistry::new_shared();
    m.relabel_zones(&[zone("example.test."), zone("example.net.")]);
    m.zone_query(&zone("example.test."), ResponseCode::NoError);
    m.zone_query(&zone("EXAMPLE.test."), ResponseCode::NoError);
    m.relabel_zones(&[zone("example.test."), zone("lab.example.test.")]);
    let s = m.snapshot();
    assert_eq!(
        s.value(
            "dns_zone_queries_total",
            &[("zone", "example.test"), ("rcode", "NOERROR")]
        ),
        Some(2.0)
    );
    assert_eq!(
        s.value(
            "dns_zone_queries_total",
            &[("zone", "lab.example.test"), ("rcode", "NOERROR")]
        ),
        Some(0.0)
    );
}

#[test]
fn removed_zone_drops_out() {
    let m = MetricsRegistry::new_shared();
    m.relabel_zones(&[zone("example.net.")]);
    m.zone_query(&zone("example.net."), ResponseCode::NoError);
    m.relabel_zones(&[]);
    let s = m.snapshot();
    assert_eq!(
        s.value(
            "dns_zone_queries_total",
            &[("zone", "example.net"), ("rcode", "NOERROR")]
        ),
        None
    );
    m.zone_query(&zone("example.net."), ResponseCode::NoError);
}

#[test]
fn upstream_counts_survive_relabel() {
    let m = MetricsRegistry::new_shared();
    let keys = vec![("default".to_string(), "198.51.100.1:53".to_string())];
    m.relabel_upstreams(&keys);
    m.upstream(
        "default",
        "198.51.100.1:53",
        UpstreamResult::Timeout,
        Duration::from_secs(2),
    );
    m.upstream_healthy("198.51.100.1:53", false);
    m.relabel_upstreams(&keys);
    let s = m.snapshot();
    let l = [("pool", "default"), ("upstream", "198.51.100.1:53")];
    assert_eq!(
        s.value(
            "upstream_attempts_total",
            &[l[0], l[1], ("result", "timeout")]
        ),
        Some(1.0)
    );
    assert_eq!(s.value("upstream_healthy", &l), Some(0.0));
}

#[test]
fn cold_series_set_add_and_clear() {
    let m = MetricsRegistry::new_shared();
    m.set(Metric::ZoneRecords, &[("zone", "example.test")], 14.0);
    m.add(Metric::SyncHeldTotal, &[("reason", "bulk")], 1);
    m.add(Metric::SyncHeldTotal, &[("reason", "bulk")], 2);
    let s = m.snapshot();
    assert_eq!(
        s.value("zone_records", &[("zone", "example.test")]),
        Some(14.0)
    );
    assert_eq!(s.value("sync_held_total", &[("reason", "bulk")]), Some(3.0));
    m.clear(Metric::ZoneRecords);
    assert_eq!(
        m.snapshot()
            .value("zone_records", &[("zone", "example.test")]),
        None
    );
}

#[test]
fn recording_a_query_allocates_nothing() {
    use support::counting_alloc::CountingAlloc;
    let m = MetricsRegistry::new_shared();
    let z = zone("example.test.");
    m.relabel_zones(std::slice::from_ref(&z));
    m.relabel_upstreams(&[("default".to_string(), "198.51.100.1:53".to_string())]);
    let before = CountingAlloc::count();
    for _ in 0..100 {
        m.query(
            ListenerLabel::Udp,
            StepLabel::Zone,
            ResponseCode::NoError,
            Duration::from_micros(80),
        );
        m.zone_query(&z, ResponseCode::NoError);
        m.upstream(
            "default",
            "198.51.100.1:53",
            UpstreamResult::Ok,
            Duration::from_millis(4),
        );
    }
    assert_eq!(CountingAlloc::count() - before, 0);
}
