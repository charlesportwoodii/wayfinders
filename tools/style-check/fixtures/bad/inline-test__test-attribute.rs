// style-fixture-path: src/thing.rs
pub struct Thing;

impl Thing {
    #[test]
    fn works() {}

    #[tokio::test]
    async fn also_works() {}
}
