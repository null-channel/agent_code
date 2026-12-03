//! Client TLS: system trust roots, an extra CA file, or a pinned
//! certificate fingerprint.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, RootCertStore, SignatureScheme};

use super::{CertFingerprint, TlsError, provider, read_certs};

/// Which built-in trust roots a client starts from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TrustRoots {
    /// The operating system's certificate store.
    #[default]
    System,
    /// None: only [`TlsClientOptions::extra_ca_file`] (or a pin) is trusted.
    None,
}

/// How a client verifies the server's certificate.
///
/// With [`Self::pinned_fingerprint`] set, the server's leaf certificate must
/// have exactly that SHA-256 fingerprint; trust roots and the host name are
/// then not consulted, which is what makes a self-signed certificate usable.
/// The handshake signature is still verified, so the server must hold the
/// certificate's key.
#[derive(Debug, Clone, Default)]
pub struct TlsClientOptions {
    /// The built-in roots.
    pub roots: TrustRoots,
    /// A PEM file of extra CA certificates to trust.
    pub extra_ca_file: Option<PathBuf>,
    /// Accept only a leaf certificate with this fingerprint.
    pub pinned_fingerprint: Option<CertFingerprint>,
}

/// A built client configuration, plus the slot where a pin mismatch is
/// recorded so the caller can report it as a typed error.
pub(crate) struct ClientTls {
    pub(crate) config: Arc<rustls::ClientConfig>,
    pub(crate) mismatch: Option<Arc<Mutex<Option<CertFingerprint>>>>,
}

impl ClientTls {
    /// The fingerprint a pinned handshake saw instead of the pin, if any.
    pub(crate) fn pin_mismatch(&self) -> Option<CertFingerprint> {
        let slot = self.mismatch.as_ref()?;
        slot.lock().ok().and_then(|g| *g)
    }
}

impl TlsClientOptions {
    /// Whether anything here departs from the defaults (a pin, an extra
    /// CA, no system roots): a sign the caller meant to use TLS.
    pub fn expects_tls(&self) -> bool {
        self.pinned_fingerprint.is_some()
            || self.extra_ca_file.is_some()
            || self.roots != TrustRoots::System
    }

    pub(crate) fn build(&self) -> Result<ClientTls, TlsError> {
        let provider = provider();
        let builder = rustls::ClientConfig::builder_with_provider(Arc::clone(&provider))
            .with_safe_default_protocol_versions()?;
        let (mut config, mismatch) = if let Some(expected) = self.pinned_fingerprint {
            let slot = Arc::new(Mutex::new(None));
            let verifier = PinVerifier {
                expected,
                provider,
                seen: Arc::clone(&slot),
            };
            let config = builder
                .dangerous()
                .with_custom_certificate_verifier(Arc::new(verifier))
                .with_no_client_auth();
            (config, Some(slot))
        } else {
            let mut store = RootCertStore::empty();
            if self.roots == TrustRoots::System {
                let found = rustls_native_certs::load_native_certs();
                for error in &found.errors {
                    tracing::debug!(%error, "skipping unreadable system certificate");
                }
                store.add_parsable_certificates(found.certs);
            }
            if let Some(path) = &self.extra_ca_file {
                for cert in read_certs(path)? {
                    store.add(cert)?;
                }
            }
            if store.is_empty() {
                return Err(TlsError::NoTrustRoots);
            }
            let config = builder.with_root_certificates(store).with_no_client_auth();
            (config, None)
        };
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        Ok(ClientTls {
            config: Arc::new(config),
            mismatch,
        })
    }
}

/// Accepts exactly one leaf certificate, by fingerprint.
#[derive(Debug)]
struct PinVerifier {
    expected: CertFingerprint,
    provider: Arc<CryptoProvider>,
    seen: Arc<Mutex<Option<CertFingerprint>>>,
}

impl ServerCertVerifier for PinVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let actual = CertFingerprint::of_der(end_entity);
        if actual == self.expected {
            return Ok(ServerCertVerified::assertion());
        }
        if let Ok(mut slot) = self.seen.lock() {
            *slot = Some(actual);
        }
        Err(rustls::Error::InvalidCertificate(
            rustls::CertificateError::ApplicationVerificationFailure,
        ))
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_roots_is_an_error() {
        let options = TlsClientOptions {
            roots: TrustRoots::None,
            ..Default::default()
        };
        assert!(matches!(options.build(), Err(TlsError::NoTrustRoots)));
    }

    #[test]
    fn pin_needs_no_roots() {
        let options = TlsClientOptions {
            roots: TrustRoots::None,
            pinned_fingerprint: Some(CertFingerprint::of_der(b"x")),
            ..Default::default()
        };
        let built = options.build().unwrap();
        assert!(built.pin_mismatch().is_none());
    }
}
