// style-fixture-path: src/dns/server.rs
pub struct Server;

impl Server {
    pub fn run(&self) {
        print!("server started");
        eprint!("server started");
        dbg!(1);
    }
}
