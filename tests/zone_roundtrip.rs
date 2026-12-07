use chrono::NaiveDate;
use hickory_proto::rr::{RData, RecordType};
use wayfinder::zone::{self, Zone, ZoneError, serial};

const FIXTURE: &str = include_str!("fixtures/zones/example.test.db");

fn load() -> Zone {
    zone::parse("example.test.", FIXTURE).expect("fixture parses")
}

fn count(z: &Zone, t: RecordType) -> usize {
    z.records
        .iter()
        .filter(|r| r.data.record_type() == t)
        .count()
}

fn note_of(z: &Zone, name: &str, t: RecordType) -> Option<String> {
    z.records
        .iter()
        .find(|r| r.name.to_string() == name && r.data.record_type() == t)
        .and_then(|r| r.note.clone())
}

#[test]
fn parse_keeps_every_record() {
    let z = load();
    assert_eq!(z.origin.to_string(), "example.test.");
    assert_eq!(count(&z, RecordType::NS), 2);
    assert_eq!(count(&z, RecordType::A), 3);
    assert_eq!(count(&z, RecordType::AAAA), 1);
    assert_eq!(count(&z, RecordType::CNAME), 4);
    assert_eq!(count(&z, RecordType::MX), 1);
    assert_eq!(count(&z, RecordType::TXT), 1);
    assert_eq!(count(&z, RecordType::SRV), 1);
    assert_eq!(count(&z, RecordType::SOA), 0);
    assert_eq!(z.raw.len(), 1);
    assert_eq!(z.record_count(), 14);
    assert_eq!(z.soa.serial, 2025080101);
    assert_eq!(z.soa.refresh, 3600);
    assert_eq!(z.soa.minimum, 300);
    assert_eq!(z.soa.ttl, 300);
    assert_eq!(z.soa.mname.to_string(), "ns1.example.test.");
    assert!(
        z.records
            .iter()
            .any(|r| r.name.to_string() == "*.lab.example.test.")
    );
    let www = z
        .records
        .iter()
        .find(|r| r.name.to_string() == "www.example.test.")
        .unwrap();
    assert_eq!(www.ttl, Some(600));
    assert!(matches!(www.data, RData::A(_)));
}

#[test]
fn notes_survive_round_trip() {
    let z = load();
    assert_eq!(
        note_of(&z, "www.example.test.", RecordType::A).as_deref(),
        Some("web front")
    );
    assert_eq!(
        note_of(&z, "example.test.", RecordType::TXT).as_deref(),
        Some("spf policy")
    );
    assert_eq!(z.records.iter().filter(|r| r.note.is_some()).count(), 2);
    let again = zone::parse("example.test.", &z.to_text()).expect("output parses");
    assert_eq!(again.records, z.records);
    assert_eq!(again.raw, z.raw);
    assert_eq!(again.soa, z.soa);
    assert_eq!(again.to_text(), z.to_text());
}

#[test]
fn raw_types_kept_verbatim() {
    let z = load();
    assert_eq!(z.raw[0].name.to_string(), "example.test.");
    assert_eq!(z.raw[0].text, "@       IN CAA 0 issue \"ca.example.net\"");
    assert!(z.to_text().contains(&z.raw[0].text));
}

#[test]
fn output_sorted_with_header() {
    let text = load().to_text();
    let first = text.lines().next().unwrap();
    assert_eq!(first, "; managed by wayfinder, edit in the UI");
    let body: Vec<&str> = text
        .lines()
        .filter(|l| !l.starts_with(';') && !l.starts_with('$') && !l.trim().is_empty())
        .collect();
    let a = body
        .iter()
        .position(|l| l.starts_with("alias.example.test."))
        .unwrap();
    let n1 = body
        .iter()
        .position(|l| l.starts_with("ns1.example.test."))
        .unwrap();
    let w = body
        .iter()
        .position(|l| l.starts_with("www.example.test."))
        .unwrap();
    assert!(a < n1 && n1 < w);
    // same name: types in order (A before NS before MX is by type code: NS=2 < MX=15 < TXT=16)
    let ns = body.iter().position(|l| l.contains(" NS ")).unwrap();
    let mx = body.iter().position(|l| l.contains(" MX ")).unwrap();
    let txt = body.iter().position(|l| l.contains(" TXT ")).unwrap();
    assert!(ns < mx && mx < txt);
}

#[test]
fn include_and_generate_refused() {
    let inc = format!("$INCLUDE other.db\n{FIXTURE}");
    assert!(matches!(
        zone::parse("example.test.", &inc),
        Err(ZoneError::Unsupported(_))
    ));
    let generate = format!("{FIXTURE}\n$GENERATE 1-4 h$ A 192.0.2.$\n");
    assert!(matches!(
        zone::parse("example.test.", &generate),
        Err(ZoneError::Unsupported(_))
    ));
}

#[test]
fn bad_text_is_a_parse_error() {
    assert!(matches!(
        zone::parse("example.test.", "www IN A not-an-ip\n"),
        Err(ZoneError::Parse(_))
    ));
}

#[test]
fn serial_next() {
    let d = |y, m, day| NaiveDate::from_ymd_opt(y, m, day).unwrap();
    assert_eq!(serial::next(2025080101, d(2025, 8, 1)), 2025080102);
    assert_eq!(serial::next(2025080101, d(2026, 12, 6)), 2026120600);
    assert_eq!(serial::next(7, d(2026, 12, 6)), 8);
    assert_eq!(serial::next(2025080199, d(2025, 8, 1)), 2025080200);
}

#[test]
fn bump_serial_updates_soa() {
    let mut z = load();
    z.bump_serial(NaiveDate::from_ymd_opt(2026, 12, 6).unwrap());
    assert_eq!(z.soa.serial, 2026120600);
}
