//! One-time import of a CoreDNS Corefile into Consul KV.
//!
//! Understood: server blocks `<zone>:<port>` with `forward`, `hosts { ... }`, `file <path> <zone>`
//! and `cache <n>`. Blocks that only relay to a local address, blocks with a scheme (`tls://`),
//! and all other plugins are ignored and listed in the summary.

mod corefile_importer;
mod corefile_node;
mod import_plan;

pub use corefile_importer::CorefileImporter;
pub use import_plan::ImportPlan;
