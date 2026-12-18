use wayfinder::errors::ApiError;
use wayfinder::http::api::batch::{BatchEngine, BatchRequest, RecordRef};
use wayfinder::http::api::records::{DnsRecord, RecordInput, RecordMapper};
use wayfinder::overrides::Overrides;

fn records() -> Vec<DnsRecord> {
    let mut all = RecordMapper::from_overrides(
        &Overrides::parse("192.0.2.1 a.example.test\n192.0.2.2 b.example.test # two\n").unwrap(),
    );
    let mut raw = all[0].clone();
    raw.name = "raw.example.test".into();
    raw.id = "ffffffffffffffff".into();
    raw.read_only = true;
    all.push(raw);
    all
}

fn build(i: &RecordInput, at: &str) -> Result<DnsRecord, ApiError> {
    RecordMapper::to_override(i, at)
}

fn new(name: &str, ip: &str) -> RecordInput {
    RecordInput {
        name: Some(name.into()),
        content: Some(ip.into()),
        ..RecordInput::default()
    }
}

#[test]
fn order_is_deletes_patches_puts_posts() {
    let r = records();
    let (a, b) = (r[0].id.clone(), r[1].id.clone());
    let req = BatchRequest {
        deletes: vec![RecordRef { id: a }],
        patches: vec![RecordInput {
            id: Some(b),
            content: Some("192.0.2.22".into()),
            ..RecordInput::default()
        }],
        posts: vec![new("a.example.test", "192.0.2.1")],
        ..BatchRequest::default()
    };
    let (after, out) = BatchEngine::apply(r, &req, build).unwrap();
    assert_eq!(out.deletes.len(), 1);
    assert_eq!(out.patches[0].content, "192.0.2.22");
    assert_eq!(out.patches[0].comment.as_deref(), Some("two"));
    assert_eq!(out.posts[0].name, "a.example.test");
    assert_eq!(after.len(), 3);
}

#[test]
fn stale_id_is_404_and_nothing_changes() {
    let req = BatchRequest::delete("0000000000000000", false);
    let err = BatchEngine::apply(records(), &req, build).unwrap_err();
    assert_eq!(err.status().as_u16(), 404);
    assert_eq!(err.code(), 1002);
}

#[test]
fn same_id_twice_is_422() {
    let r = records();
    let id = r[0].id.clone();
    let req = BatchRequest {
        deletes: vec![RecordRef { id: id.clone() }],
        patches: vec![RecordInput {
            id: Some(id),
            content: Some("192.0.2.9".into()),
            ..RecordInput::default()
        }],
        ..BatchRequest::default()
    };
    let err = BatchEngine::apply(r, &req, build).unwrap_err();
    assert_eq!(err.status().as_u16(), 422);
    assert_eq!(err.code(), 1001);
}

#[test]
fn read_only_record_cannot_be_targeted() {
    let err = BatchEngine::apply(
        records(),
        &BatchRequest::delete("ffffffffffffffff", false),
        build,
    )
    .unwrap_err();
    assert_eq!(err.code(), 1001);
}

#[test]
fn patch_changes_only_given_fields() {
    let r = records();
    let req = BatchRequest::patch(
        &r[1].id,
        RecordInput {
            comment: Some("renamed".into()),
            ..RecordInput::default()
        },
        false,
    );
    let (_, out) = BatchEngine::apply(r.clone(), &req, build).unwrap();
    assert_eq!(out.patches[0].content, r[1].content);
    assert_eq!(out.patches[0].name, r[1].name);
    assert_eq!(out.patches[0].comment.as_deref(), Some("renamed"));
    assert_eq!(out.patches[0].id, r[1].id);
}

#[test]
fn duplicate_record_is_409() {
    let err = BatchEngine::apply(
        records(),
        &BatchRequest::post(new("a.example.test", "192.0.2.1"), false),
        build,
    )
    .unwrap_err();
    assert_eq!(err.status().as_u16(), 409);
    assert_eq!(err.code(), 1003);
}

#[test]
fn empty_batch_and_post_with_id_are_422() {
    assert_eq!(
        BatchEngine::apply(records(), &BatchRequest::default(), build)
            .unwrap_err()
            .code(),
        1001
    );
    let mut p = new("c.example.test", "192.0.2.3");
    p.id = Some("x".into());
    assert_eq!(
        BatchEngine::apply(records(), &BatchRequest::post(p, false), build)
            .unwrap_err()
            .code(),
        1001
    );
}

#[test]
fn put_replaces_the_whole_record() {
    let r = records();
    let req = BatchRequest::put(&r[1].id, new("b.example.test", "192.0.2.20"), false);
    let (after, out) = BatchEngine::apply(r.clone(), &req, build).unwrap();
    assert_eq!(out.puts[0].content, "192.0.2.20");
    assert_eq!(out.puts[0].comment, None);
    assert_ne!(out.puts[0].id, r[1].id);
    assert_eq!(after.len(), r.len());
}

#[test]
fn empty_comment_clears_it() {
    let r = records();
    let req = BatchRequest::patch(
        &r[1].id,
        RecordInput {
            comment: Some(String::new()),
            ..RecordInput::default()
        },
        false,
    );
    let (_, out) = BatchEngine::apply(r, &req, build).unwrap();
    assert_eq!(out.patches[0].comment, None);
}

#[test]
fn untouched_duplicates_do_not_block_a_batch() {
    let mut r = records();
    r.push(r[0].clone());
    let req = BatchRequest::post(new("c.example.test", "192.0.2.3"), false);
    assert!(BatchEngine::apply(r, &req, build).is_ok());
}

#[test]
fn delete_then_post_of_same_record_keeps_its_id() {
    let r = records();
    let id = r[0].id.clone();
    let req = BatchRequest {
        deletes: vec![RecordRef { id: id.clone() }],
        posts: vec![new("a.example.test", "192.0.2.1")],
        ..BatchRequest::default()
    };
    let (_, out) = BatchEngine::apply(r, &req, build).unwrap();
    assert_eq!(out.posts[0].id, id);
}
