use std::path::Path;

use hickory_proto::rr::Name;

pub struct NameList;

impl NameList {
    /// Names from a file: one per line, blank lines and `#` comments skipped. Each name is
    /// returned as a fully qualified name with the trailing dot.
    pub fn read(path: &Path) -> Result<Vec<String>, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read `{}`: {e}", path.display()))?;
        let mut names = Vec::new();
        for (i, line) in text.lines().enumerate() {
            let line = line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let name = Name::from_ascii(line)
                .map_err(|e| format!("{}:{}: bad name `{line}`: {e}", path.display(), i + 1))?;
            let mut fqdn = name.to_ascii();
            if !fqdn.ends_with('.') {
                fqdn.push('.');
            }
            names.push(fqdn);
        }
        Ok(names)
    }
}
