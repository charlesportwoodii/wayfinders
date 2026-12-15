/// A new certificate chain and key in PEM, and the ACME account when a new one was created.
#[derive(Clone, PartialEq, Eq)]
pub struct IssuedCert {
    pub cert_pem: Vec<u8>,
    pub key_pem: Vec<u8>,
    pub account: Option<Vec<u8>>,
}

impl IssuedCert {
    pub fn new(cert_pem: Vec<u8>, key_pem: Vec<u8>, account: Option<Vec<u8>>) -> IssuedCert {
        IssuedCert {
            cert_pem,
            key_pem,
            account,
        }
    }
}
