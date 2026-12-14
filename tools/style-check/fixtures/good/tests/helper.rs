// style-fixture-path: tests/main.rs
fn start_node() -> u32 {
    7
}

#[test]
fn uses_helper() {
    assert_eq!(start_node(), 7);
}
