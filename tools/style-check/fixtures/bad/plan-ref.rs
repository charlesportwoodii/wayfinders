// style-fixture-path: src/store/applier.rs
pub struct Applier;

impl Applier {
    pub fn run(&self) {
        // Step 3 applies the snapshot
        self.apply();
    }
}
