use rustls::pki_types::CertificateDer;

pub struct Pem {
    pub cert: String,
    pub key: String,
    pub der: CertificateDer<'static>,
}
