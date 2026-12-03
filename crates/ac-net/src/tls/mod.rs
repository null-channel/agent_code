//! TLS with rustls (ring provider): server configuration from PEM files,
//! self-signed certificate generation, certificate fingerprints, and the
//! client configuration in [`client`].
//!
//! Every configuration names its crypto provider explicitly, so nothing
//! depends on a process-wide default provider being installed.

pub mod client;

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::Arc;

use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use sha2::{Digest, Sha256};

/// A TLS configuration or handshake failure.
#[derive(Debug, thiserror::Error)]
pub enum TlsError {
    /// A certificate or key file could not be read.
    #[error("cannot read {path}: {source}")]
    ReadFile {
        /// The file.
        path: PathBuf,
        /// The error.
        source: io::Error,
    },
    /// A certificate or key file could not be written.
    #[error("cannot write {path}: {source}")]
    WriteFile {
        /// The file.
        path: PathBuf,
        /// The error.
        source: io::Error,
    },
    /// A file (or symbolic link) is already at the destination and the
    /// caller did not ask to overwrite it. Nothing was written.
    #[error("{0} already exists; refusing to overwrite it")]
    Exists(PathBuf),
    /// The PEM data holds no certificate.
    #[error("no certificate found in {0}")]
    NoCertificate(String),
    /// The PEM data holds no private key.
    #[error("no private key found in {0}")]
    NoPrivateKey(String),
    /// The PEM data is malformed.
    #[error("invalid PEM in {what}: {reason}")]
    InvalidPem {
        /// Which input.
        what: String,
        /// The parser's message.
        reason: String,
    },
    /// rustls rejected the configuration (for example a key that does not
    /// match the certificate).
    #[error("TLS configuration error: {0}")]
    Config(#[from] rustls::Error),
    /// Certificate generation failed.
    #[error("certificate generation failed: {0}")]
    Generate(String),
    /// The client has no trust roots: the system store is empty or disabled
    /// and no extra CA or pin was given.
    #[error("no trust roots: the system store is empty or disabled and no CA file or pin is set")]
    NoTrustRoots,
    /// A fingerprint string could not be parsed.
    #[error("invalid certificate fingerprint `{0}`: expected 32 hex bytes")]
    InvalidFingerprint(String),
    /// The TLS handshake failed.
    #[error("TLS handshake failed: {0}")]
    Handshake(String),
}

/// The SHA-256 fingerprint of a DER certificate.
///
/// Displays as 32 colon-separated uppercase hex bytes, the format of
/// `openssl x509 -noout -fingerprint -sha256`. Parsing accepts that, plain
/// hex in any case, and an optional `sha256:` prefix.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct CertFingerprint([u8; 32]);

impl CertFingerprint {
    /// The fingerprint of a DER-encoded certificate.
    pub fn of_der(der: &[u8]) -> Self {
        Self(Sha256::digest(der).into())
    }

    /// The raw digest.
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl fmt::Display for CertFingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, b) in self.0.iter().enumerate() {
            if i > 0 {
                f.write_str(":")?;
            }
            write!(f, "{b:02X}")?;
        }
        Ok(())
    }
}

impl fmt::Debug for CertFingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CertFingerprint({self})")
    }
}

impl FromStr for CertFingerprint {
    type Err = TlsError;

    fn from_str(s: &str) -> Result<Self, TlsError> {
        let trimmed = s.trim();
        let body = trimmed
            .get(..7)
            .filter(|p| p.eq_ignore_ascii_case("sha256:"))
            .map_or(trimmed, |_| &trimmed[7..]);
        let hex_digits: String = body.chars().filter(|c| *c != ':').collect();
        let mut out = [0u8; 32];
        hex::decode_to_slice(&hex_digits, &mut out)
            .map_err(|_| TlsError::InvalidFingerprint(s.to_owned()))?;
        Ok(Self(out))
    }
}

/// The crypto provider every configuration in this crate uses.
pub(crate) fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

fn read_file(path: &Path) -> Result<Vec<u8>, TlsError> {
    fs::read(path).map_err(|source| TlsError::ReadFile {
        path: path.to_path_buf(),
        source,
    })
}

/// Parses every certificate in PEM data.
pub(crate) fn parse_certs(
    pem: &[u8],
    what: &str,
) -> Result<Vec<CertificateDer<'static>>, TlsError> {
    let certs = CertificateDer::pem_slice_iter(pem)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| TlsError::InvalidPem {
            what: what.to_owned(),
            reason: e.to_string(),
        })?;
    if certs.is_empty() {
        return Err(TlsError::NoCertificate(what.to_owned()));
    }
    Ok(certs)
}

/// Reads every certificate in a PEM file.
pub(crate) fn read_certs(path: &Path) -> Result<Vec<CertificateDer<'static>>, TlsError> {
    parse_certs(&read_file(path)?, &path.display().to_string())
}

/// A server TLS configuration: a certificate chain and its key.
#[derive(Clone)]
pub struct TlsServerConfig {
    config: Arc<rustls::ServerConfig>,
    fingerprint: CertFingerprint,
}

impl fmt::Debug for TlsServerConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TlsServerConfig")
            .field("fingerprint", &self.fingerprint)
            .finish_non_exhaustive()
    }
}

impl TlsServerConfig {
    /// Loads a PEM certificate chain (leaf first) and a PEM private key
    /// (PKCS#8, PKCS#1 or SEC1).
    pub fn from_pem_files(cert: &Path, key: &Path) -> Result<Self, TlsError> {
        let cert_pem = read_file(cert)?;
        let key_pem = read_file(key)?;
        Self::build(
            parse_certs(&cert_pem, &cert.display().to_string())?,
            parse_key(&key_pem, &key.display().to_string())?,
        )
    }

    /// Like [`Self::from_pem_files`], from PEM data in memory.
    pub fn from_pem(cert_pem: &[u8], key_pem: &[u8]) -> Result<Self, TlsError> {
        Self::build(
            parse_certs(cert_pem, "certificate")?,
            parse_key(key_pem, "private key")?,
        )
    }

    fn build(
        chain: Vec<CertificateDer<'static>>,
        key: PrivateKeyDer<'static>,
    ) -> Result<Self, TlsError> {
        let fingerprint = chain
            .first()
            .map(|c| CertFingerprint::of_der(c))
            .ok_or_else(|| TlsError::NoCertificate("certificate chain".into()))?;
        let mut config = rustls::ServerConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()?
            .with_no_client_auth()
            .with_single_cert(chain, key)?;
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        Ok(Self {
            config: Arc::new(config),
            fingerprint,
        })
    }

    /// The SHA-256 fingerprint of the leaf certificate, for clients to pin.
    pub fn fingerprint(&self) -> CertFingerprint {
        self.fingerprint
    }

    pub(crate) fn acceptor(&self) -> tokio_rustls::TlsAcceptor {
        tokio_rustls::TlsAcceptor::from(Arc::clone(&self.config))
    }
}

fn parse_key(pem: &[u8], what: &str) -> Result<PrivateKeyDer<'static>, TlsError> {
    PrivateKeyDer::from_pem_slice(pem).map_err(|e| match e {
        rustls::pki_types::pem::Error::NoItemsFound => TlsError::NoPrivateKey(what.to_owned()),
        other => TlsError::InvalidPem {
            what: what.to_owned(),
            reason: other.to_string(),
        },
    })
}

/// A generated self-signed certificate.
#[derive(Clone)]
pub struct SelfSigned {
    /// The certificate, PEM.
    pub cert_pem: String,
    /// The private key, PEM (PKCS#8).
    pub key_pem: String,
    /// The certificate's fingerprint, for clients to pin.
    pub fingerprint: CertFingerprint,
}

impl fmt::Debug for SelfSigned {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SelfSigned")
            .field("fingerprint", &self.fingerprint)
            .finish_non_exhaustive()
    }
}

/// Generates a self-signed certificate (ECDSA P-256) for the given names.
/// A name that parses as an IP address becomes an IP SAN, anything else a
/// DNS SAN. Clients connect to it by pinning [`SelfSigned::fingerprint`].
pub fn generate_self_signed(names: &[String]) -> Result<SelfSigned, TlsError> {
    let generated = rcgen::generate_simple_self_signed(names.to_vec())
        .map_err(|e| TlsError::Generate(e.to_string()))?;
    Ok(SelfSigned {
        cert_pem: generated.cert.pem(),
        key_pem: generated.signing_key.serialize_pem(),
        fingerprint: CertFingerprint::of_der(generated.cert.der()),
    })
}

/// Generates a self-signed certificate and writes it to `cert_path` (mode
/// 0644) and its key to `key_path` (mode 0600). Returns the fingerprint.
///
/// Each file is created new with its final mode, so the key is never
/// readable by others, not even briefly. A symbolic link at either
/// destination is never followed.
///
/// With `overwrite` false, an existing file (or symlink) at either path is
/// refused with [`TlsError::Exists`] and nothing is written. With
/// `overwrite` true, each file is written to a new temporary file next to
/// it and renamed over the destination, which replaces a symlink there
/// rather than writing through it.
pub fn write_self_signed(
    names: &[String],
    cert_path: &Path,
    key_path: &Path,
    overwrite: bool,
) -> Result<CertFingerprint, TlsError> {
    let generated = generate_self_signed(names)?;
    if !overwrite {
        for path in [key_path, cert_path] {
            if fs::symlink_metadata(path).is_ok() {
                return Err(TlsError::Exists(path.to_path_buf()));
            }
        }
    }
    write_new(key_path, 0o600, &generated.key_pem, overwrite)?;
    if let Err(e) = write_new(cert_path, 0o644, &generated.cert_pem, overwrite) {
        if !overwrite {
            // Do not leave a key without its certificate.
            let _ = fs::remove_file(key_path);
        }
        return Err(e);
    }
    Ok(generated.fingerprint)
}

/// Writes `data` to a file created new at `path` with `mode`, or (with
/// `overwrite`) to a new temporary file renamed over `path`.
fn write_new(path: &Path, mode: u32, data: &str, overwrite: bool) -> Result<(), TlsError> {
    let err = |source| TlsError::WriteFile {
        path: path.to_path_buf(),
        source,
    };
    if !overwrite {
        return create_new(path, mode, data).map_err(|e| match e.kind() {
            io::ErrorKind::AlreadyExists => TlsError::Exists(path.to_path_buf()),
            _ => err(e),
        });
    }
    let mut name = path
        .file_name()
        .ok_or_else(|| err(io::Error::other("the path has no file name")))?
        .to_owned();
    name.push(format!(".{}.tmp", std::process::id()));
    let tmp = path.with_file_name(name);
    // A leftover from a crashed run (removing a symlink removes the link).
    let _ = fs::remove_file(&tmp);
    let result = create_new(&tmp, mode, data).and_then(|()| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.map_err(err)
}

/// Creates `path` (failing if anything, even a dangling symlink, is there)
/// with `mode` from the start, and writes `data`.
fn create_new(path: &Path, mode: u32, data: &str) -> io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)?;
    // The umask may have taken bits away from a public certificate.
    file.set_permissions(fs::Permissions::from_mode(mode))?;
    file.write_all(data.as_bytes())?;
    file.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_round_trips_in_every_spelling() {
        let fp = CertFingerprint::of_der(b"hello");
        let shown = fp.to_string();
        assert_eq!(shown.len(), 32 * 3 - 1);
        assert_eq!(shown.parse::<CertFingerprint>().unwrap(), fp);
        let plain = hex::encode(fp.as_bytes());
        assert_eq!(plain.parse::<CertFingerprint>().unwrap(), fp);
        assert_eq!(
            format!("SHA256:{}", plain.to_uppercase())
                .parse::<CertFingerprint>()
                .unwrap(),
            fp
        );
        assert!("abcd".parse::<CertFingerprint>().is_err());
    }

    #[test]
    fn generated_certificate_loads_and_matches_its_fingerprint() {
        let generated = generate_self_signed(&["localhost".into(), "127.0.0.1".into()]).unwrap();
        let config =
            TlsServerConfig::from_pem(generated.cert_pem.as_bytes(), generated.key_pem.as_bytes())
                .unwrap();
        assert_eq!(config.fingerprint(), generated.fingerprint);
    }

    #[test]
    fn mismatched_key_is_refused() {
        let a = generate_self_signed(&["localhost".into()]).unwrap();
        let b = generate_self_signed(&["localhost".into()]).unwrap();
        assert!(TlsServerConfig::from_pem(a.cert_pem.as_bytes(), b.key_pem.as_bytes()).is_err());
        assert!(matches!(
            TlsServerConfig::from_pem(a.cert_pem.as_bytes(), b"").unwrap_err(),
            TlsError::NoPrivateKey(_)
        ));
    }

    #[test]
    fn written_key_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let cert = dir.path().join("cert.pem");
        let key = dir.path().join("key.pem");
        let fp = write_self_signed(&["localhost".into()], &cert, &key, false).unwrap();
        let mode = fs::metadata(&key).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(
            TlsServerConfig::from_pem_files(&cert, &key)
                .unwrap()
                .fingerprint(),
            fp
        );
    }

    #[test]
    fn existing_files_are_kept_unless_overwrite_is_asked() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let cert = dir.path().join("cert.pem");
        let key = dir.path().join("key.pem");
        let names = ["localhost".to_owned()];
        let first = write_self_signed(&names, &cert, &key, false).unwrap();
        let key_before = fs::read(&key).unwrap();
        match write_self_signed(&names, &cert, &key, false) {
            Err(TlsError::Exists(p)) => assert_eq!(p, key),
            other => panic!("expected Exists, got {other:?}"),
        }
        assert_eq!(fs::read(&key).unwrap(), key_before, "key untouched");

        // A loose existing key is replaced by a new file with mode 0600.
        fs::set_permissions(&key, fs::Permissions::from_mode(0o644)).unwrap();
        let second = write_self_signed(&names, &cert, &key, true).unwrap();
        assert_ne!(first, second);
        assert_eq!(
            fs::metadata(&key).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            TlsServerConfig::from_pem_files(&cert, &key)
                .unwrap()
                .fingerprint(),
            second
        );
        let leftovers: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .filter(|n| n.to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    #[test]
    fn symlinks_at_the_destination_are_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target");
        fs::write(&target, b"precious").unwrap();
        let cert = dir.path().join("cert.pem");
        let key = dir.path().join("key.pem");
        std::os::unix::fs::symlink(&target, &key).unwrap();
        let names = ["localhost".to_owned()];

        assert!(matches!(
            write_self_signed(&names, &cert, &key, false),
            Err(TlsError::Exists(_))
        ));
        assert_eq!(fs::read(&target).unwrap(), b"precious");
        assert!(!cert.exists(), "nothing written");

        // A dangling link is refused too (it would create the target).
        let dangling = dir.path().join("dangling-key.pem");
        std::os::unix::fs::symlink(dir.path().join("nowhere"), &dangling).unwrap();
        assert!(write_self_signed(&names, &cert, &dangling, false).is_err());
        assert!(!dir.path().join("nowhere").exists());

        // Overwriting replaces the link itself, not the file it points to.
        write_self_signed(&names, &cert, &key, true).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"precious");
        assert!(!fs::symlink_metadata(&key).unwrap().file_type().is_symlink());
    }
}
