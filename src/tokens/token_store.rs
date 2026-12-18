use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use arc_swap::ArcSwap;

use super::{ApiToken, StoredToken, TokenFormat};
use crate::consul::KvList;
use crate::errors::StoreError;
use crate::store::{Problem, ProblemKind};

/// Live API tokens on this node: filled from `tokens/` by the sync loop, kept in a local file
/// so they work before Consul answers, and checked from memory.
pub struct TokenStore {
    file: PathBuf,
    tokens: ArcSwap<HashMap<String, ApiToken>>,
    /// Keys and modify indexes of the `tokens/` entries last applied.
    seen: Mutex<Option<Vec<(String, u64)>>>,
    last_problems: Mutex<Vec<Problem>>,
    last_used: Mutex<HashMap<String, u64>>,
}

impl TokenStore {
    pub fn new_shared(file: PathBuf) -> Arc<TokenStore> {
        Arc::new(TokenStore {
            file,
            tokens: ArcSwap::from_pointee(HashMap::new()),
            seen: Mutex::new(None),
            last_problems: Mutex::new(Vec::new()),
            last_used: Mutex::new(HashMap::new()),
        })
    }

    /// Loads the local token file. A missing file leaves the store empty.
    pub fn load_local(&self) -> Result<(), StoreError> {
        let text = match fs::read_to_string(&self.file) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        let stored: BTreeMap<String, StoredToken> =
            serde_json::from_str(&text).map_err(|e| StoreError::Bad(e.to_string()))?;
        let tokens = stored
            .into_iter()
            .filter_map(|(id, s)| ApiToken::from_stored(&id, s).map(|t| (id, t)))
            .collect();
        self.tokens.store(Arc::new(tokens));
        Ok(())
    }

    /// Replaces the tokens with the `tokens/` entries of `list`. Returns the entries that did
    /// not parse; they are skipped and the rest still load. A list whose `tokens/` entries
    /// are unchanged since the last call does no work.
    pub fn apply(&self, list: &KvList, prefix: &str) -> Vec<Problem> {
        let dir = format!("{prefix}tokens/");
        let entries: Vec<_> = list
            .entries
            .iter()
            .filter(|e| e.key.starts_with(&dir))
            .collect();
        let keys: Vec<(String, u64)> = entries
            .iter()
            .map(|e| (e.key.clone(), e.modify_index))
            .collect();
        let mut seen = self.seen.lock().unwrap();
        if seen.as_ref() == Some(&keys) {
            return self.last_problems.lock().unwrap().clone();
        }
        let mut tokens = HashMap::new();
        let mut problems = Vec::new();
        for e in entries {
            let id = &e.key[dir.len()..];
            match Self::parse_entry(id, &e.value) {
                Some(t) => {
                    tokens.insert(id.to_string(), t);
                }
                None => problems.push(Problem {
                    key: e.key.clone(),
                    kind: ProblemKind::ParseFailed,
                    detail: "token entry is not valid".into(),
                }),
            }
        }
        if let Err(e) = self.save(&tokens) {
            curia::warn!("local token file not saved", { "error": e.to_string() });
        }
        self.tokens.store(Arc::new(tokens));
        *seen = Some(keys);
        *self.last_problems.lock().unwrap() = problems.clone();
        problems
    }

    /// The token a presented bearer value names, when it is live and its secret matches.
    pub fn verify(&self, presented: &str) -> Option<ApiToken> {
        let (id, secret) = TokenFormat::parse(presented)?;
        let tokens = self.tokens.load();
        let token = tokens.get(id)?;
        TokenFormat::matches(&token.hash, secret).then(|| token.clone())
    }

    /// Every live token, sorted by name then id.
    pub fn list(&self) -> Vec<ApiToken> {
        let mut all: Vec<ApiToken> = self.tokens.load().values().cloned().collect();
        all.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
        all
    }

    /// Records a use of `id` at `at_ms`. An older time never replaces a newer one.
    pub fn touch(&self, id: &str, at_ms: u64) {
        let mut used = self.last_used.lock().unwrap();
        let slot = used.entry(id.to_string()).or_insert(0);
        *slot = (*slot).max(at_ms);
    }

    /// Last use of each token on this node, in Unix milliseconds.
    pub fn last_used(&self) -> HashMap<String, u64> {
        self.last_used.lock().unwrap().clone()
    }

    fn parse_entry(id: &str, value: &[u8]) -> Option<ApiToken> {
        if id.len() != TokenFormat::ID_LEN || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return None;
        }
        let stored: StoredToken = serde_json::from_slice(value).ok()?;
        ApiToken::from_stored(id, stored)
    }

    fn save(&self, tokens: &HashMap<String, ApiToken>) -> Result<(), StoreError> {
        let stored: BTreeMap<&String, StoredToken> =
            tokens.iter().map(|(id, t)| (id, t.to_stored())).collect();
        let text = serde_json::to_string(&stored).map_err(|e| StoreError::Bad(e.to_string()))?;
        Self::write_atomic(&self.file, &text)
    }

    fn write_atomic(path: &Path, data: &str) -> Result<(), StoreError> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("tmp");
        {
            let mut f = fs::File::create(&tmp)?;
            f.write_all(data.as_bytes())?;
            f.sync_all()?;
        }
        fs::rename(&tmp, path)?;
        Ok(())
    }
}
