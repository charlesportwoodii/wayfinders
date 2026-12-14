// style-fixture-path: src/cli/print.rs
pub struct Print;

impl Print {
    pub fn line(text: &str) {
        println!("{text}");
    }
}
