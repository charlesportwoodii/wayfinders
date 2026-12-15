use std::time::{Duration, SystemTime};

use rustls::pki_types::CertificateDer;
use rustls::pki_types::pem::PemObject;
use x509_parser::extensions::GeneralName;
use x509_parser::prelude::{FromDer, X509Certificate};

use crate::errors::TlsError;

/// What a served certificate covers and when it is valid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CertInfo {
    /// DNS names from the subject alternative names, lowercased and sorted.
    pub names: Vec<String>,
    pub not_before: SystemTime,
    pub not_after: SystemTime,
}

impl CertInfo {
    /// Read the leaf, the first certificate in `cert_pem`.
    pub fn parse(cert_pem: &[u8]) -> Result<CertInfo, TlsError> {
        let leaf = CertificateDer::pem_slice_iter(cert_pem)
            .next()
            .ok_or_else(|| TlsError::Cert("no certificate found".into()))?
            .map_err(|e| TlsError::Cert(e.to_string()))?;
        let (_, cert) =
            X509Certificate::from_der(&leaf).map_err(|e| TlsError::Cert(e.to_string()))?;
        let mut names: Vec<String> = cert
            .subject_alternative_name()
            .map_err(|e| TlsError::Cert(e.to_string()))?
            .map(|san| {
                san.value
                    .general_names
                    .iter()
                    .filter_map(|n| match n {
                        GeneralName::DNSName(d) => Some(d.to_ascii_lowercase()),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names.dedup();
        let validity = cert.validity();
        Ok(CertInfo {
            names,
            not_before: Self::time(validity.not_before.timestamp()),
            not_after: Self::time(validity.not_after.timestamp()),
        })
    }

    fn time(secs: i64) -> SystemTime {
        if secs >= 0 {
            SystemTime::UNIX_EPOCH + Duration::from_secs(secs.unsigned_abs())
        } else {
            SystemTime::UNIX_EPOCH - Duration::from_secs(secs.unsigned_abs())
        }
    }
}
