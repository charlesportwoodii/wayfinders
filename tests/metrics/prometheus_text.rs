use std::time::Duration;

use hickory_proto::op::ResponseCode;
use wayfinder::metrics::labels::{ListenerLabel, StepLabel};
use wayfinder::metrics::{FamilySamples, MetricsRegistry, NodeMetrics, PrometheusText, Sample};

fn line_of<'a>(text: &'a str, start: &str) -> &'a str {
    text.lines()
        .find(|l| l.starts_with(start))
        .unwrap_or_else(|| panic!("no line starting {start}\n{text}"))
}

#[test]
fn counters_render_with_type_and_help() {
    let m = MetricsRegistry::new_shared();
    m.query(
        ListenerLabel::Doh,
        StepLabel::Override,
        ResponseCode::NoError,
        Duration::from_micros(200),
    );
    let text = PrometheusText::render(&[(None, &m.snapshot())]);
    assert_eq!(
        text.matches("# TYPE wayfinder_dns_queries_total counter")
            .count(),
        1
    );
    assert!(text.contains("# HELP wayfinder_dns_queries_total "));
    assert_eq!(
        line_of(
            &text,
            "wayfinder_dns_queries_total{listener=\"doh\",step=\"override\",rcode=\"NOERROR\"}"
        ),
        "wayfinder_dns_queries_total{listener=\"doh\",step=\"override\",rcode=\"NOERROR\"} 1"
    );
    assert!(text.contains("# TYPE wayfinder_dns_stream_connections gauge"));
}

#[test]
fn histogram_buckets_are_cumulative_with_sum_and_count() {
    let m = MetricsRegistry::new_shared();
    for ms in [0.3, 3.0, 3000.0] {
        m.query(
            ListenerLabel::Udp,
            StepLabel::Forward,
            ResponseCode::NoError,
            Duration::from_secs_f64(ms / 1000.0),
        );
    }
    let text = PrometheusText::render(&[(None, &m.snapshot())]);
    let base = "wayfinder_dns_query_duration_seconds_bucket{listener=\"udp\",step=\"forward\",le=";
    assert!(line_of(&text, &format!("{base}\"0.0005\"}}")).ends_with(" 1"));
    assert!(line_of(&text, &format!("{base}\"0.005\"}}")).ends_with(" 2"));
    assert!(line_of(&text, &format!("{base}\"2.5\"}}")).ends_with(" 2"));
    assert!(line_of(&text, &format!("{base}\"+Inf\"}}")).ends_with(" 3"));
    assert!(
        line_of(
            &text,
            "wayfinder_dns_query_duration_seconds_count{listener=\"udp\",step=\"forward\"}"
        )
        .ends_with(" 3")
    );
    let sum: f64 = line_of(
        &text,
        "wayfinder_dns_query_duration_seconds_sum{listener=\"udp\",step=\"forward\"}",
    )
    .rsplit(' ')
    .next()
    .unwrap()
    .parse()
    .unwrap();
    assert!((sum - 3.0033).abs() < 0.001, "{sum}");
}

#[test]
fn label_values_are_escaped() {
    let nm = NodeMetrics {
        version: NodeMetrics::VERSION,
        families: vec![FamilySamples {
            name: "api_requests_total".into(),
            samples: vec![Sample {
                suffix: String::new(),
                labels: vec![("route".into(), "a\"b\\c\nd".into())],
                value: 2.0,
            }],
        }],
    };
    let text = PrometheusText::render(&[(None, &nm)]);
    assert!(
        text.contains("wayfinder_api_requests_total{route=\"a\\\"b\\\\c\\nd\"} 2"),
        "{text}"
    );
}

#[test]
fn cluster_render_adds_node_label() {
    let a = MetricsRegistry::new_shared();
    let b = MetricsRegistry::new_shared();
    a.query(
        ListenerLabel::Udp,
        StepLabel::Zone,
        ResponseCode::NoError,
        Duration::ZERO,
    );
    let (sa, sb) = (a.snapshot(), b.snapshot());
    let text = PrometheusText::render(&[(Some("node-a"), &sa), (Some("node-b"), &sb)]);
    assert_eq!(
        text.matches("# TYPE wayfinder_dns_queries_total counter")
            .count(),
        1
    );
    assert!(text.contains("wayfinder_dns_queries_total{node=\"node-a\",listener=\"udp\",step=\"zone\",rcode=\"NOERROR\"} 1"));
    assert!(text.contains("wayfinder_dns_queries_total{node=\"node-b\",listener=\"udp\",step=\"zone\",rcode=\"NOERROR\"} 0"));
}
