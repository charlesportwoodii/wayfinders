use wayfinder::http::api::records::{DnsRecord, OverrideLines, RecordMapper};
use wayfinder::overrides::Overrides;

const TEXT: &str = "192.0.2.5 nas.example.test files.example.test media.example.test # rack\n192.0.2.9 printer.example.test\n";

fn old() -> Overrides {
    Overrides::parse(TEXT).unwrap()
}

fn records() -> Vec<DnsRecord> {
    RecordMapper::from_overrides(&old())
}

#[test]
fn unchanged_records_keep_lines_as_they_were() {
    let out = OverrideLines::rebuild(&old(), &records()).unwrap();
    assert_eq!(out.to_text(), old().to_text());
}

#[test]
fn ip_change_on_shared_line_splits_that_name_out() {
    let mut r = records();
    let files = r
        .iter_mut()
        .find(|x| x.name == "files.example.test")
        .unwrap();
    files.content = "192.0.2.6".into();
    let out = OverrideLines::rebuild(&old(), &r).unwrap();
    assert_eq!(out.entries.len(), 3);
    let first = &out.entries[0];
    assert_eq!(first.ip.to_string(), "192.0.2.5");
    assert_eq!(
        first.names.iter().map(|n| n.to_ascii()).collect::<Vec<_>>(),
        vec!["nas.example.test", "media.example.test"]
    );
    assert_eq!(first.note.as_deref(), Some("rack"));
    let last = out.entries.last().unwrap();
    assert_eq!(last.ip.to_string(), "192.0.2.6");
    assert_eq!(last.names[0].to_ascii(), "files.example.test");
    assert_eq!(last.note.as_deref(), Some("rack"));
}

#[test]
fn note_change_also_splits_the_name_out() {
    let mut r = records();
    r[0].comment = Some("moved".into());
    let out = OverrideLines::rebuild(&old(), &r).unwrap();
    assert_eq!(out.entries[0].names.len(), 2);
    assert_eq!(out.entries.last().unwrap().note.as_deref(), Some("moved"));
}

#[test]
fn new_record_is_its_own_line() {
    let mut r = records();
    let add = RecordMapper::to_override(
        &wayfinder::http::api::records::RecordInput {
            name: Some("agent.example.test".into()),
            content: Some("192.0.2.50".into()),
            ..Default::default()
        },
        "",
    )
    .unwrap();
    r.push(add);
    let out = OverrideLines::rebuild(&old(), &r).unwrap();
    assert!(out.to_text().starts_with(&old().to_text()));
    assert_eq!(out.entries.len(), 3);
    assert_eq!(out.entries[2].names[0].to_ascii(), "agent.example.test");
}

#[test]
fn removed_name_leaves_rest_of_line() {
    let r: Vec<_> = records()
        .into_iter()
        .filter(|x| x.name != "media.example.test")
        .collect();
    let out = OverrideLines::rebuild(&old(), &r).unwrap();
    assert_eq!(out.entries[0].names.len(), 2);
    assert_eq!(out.entries.len(), 2);
}

#[test]
fn last_name_removed_drops_the_line() {
    let r: Vec<_> = records()
        .into_iter()
        .filter(|x| x.name != "printer.example.test")
        .collect();
    let out = OverrideLines::rebuild(&old(), &r).unwrap();
    assert_eq!(out.entries.len(), 1);
    assert!(!out.to_text().contains("printer"));
}
