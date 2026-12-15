use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::errors::StoreError;

/// Certificate chain PEM and private key PEM.
pub type PemPair = (Vec<u8>, Vec<u8>);

/// The last good certificate and key on disk, so TLS serves at start before Consul answers.
/// Each file is written to a temp file and renamed; on Unix only the owner can read them.
pub struct TlsCopy {
    dir: PathBuf,
}

impl TlsCopy {
    pub fn new(data_dir: &Path) -> TlsCopy {
        TlsCopy {
            dir: data_dir.join("tls"),
        }
    }

    /// The saved pair, or `None` when either file is missing.
    pub fn load(&self) -> Result<Option<PemPair>, StoreError> {
        match (Self::read_opt(&self.cert())?, Self::read_opt(&self.key())?) {
            (Some(cert), Some(key)) => Ok(Some((cert, key))),
            _ => Ok(None),
        }
    }

    pub fn save(&self, cert: &[u8], key: &[u8]) -> Result<(), StoreError> {
        fs::create_dir_all(&self.dir)?;
        Self::write_atomic(&self.key(), key)?;
        Self::write_atomic(&self.cert(), cert)?;
        Ok(())
    }

    fn cert(&self) -> PathBuf {
        self.dir.join("cert.pem")
    }

    fn key(&self) -> PathBuf {
        self.dir.join("key.pem")
    }

    fn write_atomic(path: &Path, data: &[u8]) -> Result<(), StoreError> {
        let tmp = path.with_extension("tmp");
        {
            let mut opts = fs::OpenOptions::new();
            opts.write(true).create(true).truncate(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            let mut f = opts.open(&tmp)?;
            f.write_all(data)?;
            f.sync_all()?;
        }
        fs::rename(&tmp, path)?;
        Ok(())
    }

    fn read_opt(path: &Path) -> Result<Option<Vec<u8>>, StoreError> {
        match fs::read(path) {
            Ok(b) => Ok(Some(b)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
}
