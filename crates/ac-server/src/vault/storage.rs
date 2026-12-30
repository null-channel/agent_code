//! A single encrypted document protects the values, labels and memberships
//! together. Only the OS credential store holds the random encryption key.
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use aws_lc_rs::aead::{AES_256_GCM, Aad, Nonce, RandomizedNonceKey};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use super::{Error, Vault};

const FORMAT: &[u8] = b"agentcode-secrets-v1";
const LIMIT: usize = 4 * 1024 * 1024;

fn system_key(dir: &Path, create: bool) -> Result<RandomizedNonceKey, Error> {
    let account =
        crate::config::digest_hex(&Sha256::digest(dir.as_os_str().as_encoded_bytes()).into());
    let entry = keyring::Entry::new("agentcode-vault", &account).map_err(|_| Error::Locked)?;
    let key = match entry.get_secret() {
        Ok(key) => Zeroizing::new(key),
        Err(keyring::Error::NoEntry) if create => {
            let mut bytes = Zeroizing::new(vec![0; 32]);
            getrandom::fill(&mut bytes).map_err(|_| Error::Locked)?;
            entry.set_secret(&bytes).map_err(|_| Error::Locked)?;
            if Zeroizing::new(entry.get_secret().map_err(|_| Error::Locked)?) != bytes {
                return Err(Error::Locked);
            }
            bytes
        }
        _ => return Err(Error::Locked),
    };
    RandomizedNonceKey::new(&AES_256_GCM, &key).map_err(|_| Error::Locked)
}

pub(super) struct File {
    path: PathBuf,
    original: Option<Vec<u8>>,
    pub vault: Vault,
}

fn read(path: &Path) -> Result<Option<Vec<u8>>, Error> {
    match fs::symlink_metadata(path) {
        Ok(info) if info.is_file() && info.len() <= LIMIT as u64 => {
            fs::read(path).map(Some).map_err(|_| Error::Storage)
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        _ => Err(Error::Storage),
    }
}

impl File {
    pub fn open(dir: &Path) -> Result<Self, Error> {
        Self::load(dir, || system_key(dir, false))
    }

    fn load(
        dir: &Path,
        key: impl FnOnce() -> Result<RandomizedNonceKey, Error>,
    ) -> Result<Self, Error> {
        if !dir.is_absolute() {
            return Err(Error::Storage);
        }
        let path = dir.join("secrets.v1");
        let original = read(&path)?;
        let vault = match &original {
            None => Vault::default(),
            Some(bytes) => {
                let (nonce, encrypted) = bytes
                    .split_at_checked(AES_256_GCM.nonce_len())
                    .ok_or(Error::Storage)?;
                let nonce = Nonce::try_assume_unique_for_key(nonce).map_err(|_| Error::Storage)?;
                let mut buf = Zeroizing::new(encrypted.to_vec());
                let plain = key()?
                    .open_in_place(nonce, Aad::from(FORMAT), &mut buf)
                    .map_err(|_| Error::Storage)?;
                serde_json::from_slice(plain).map_err(|_| Error::Storage)?
            }
        };
        Ok(Self {
            path,
            original,
            vault,
        })
    }

    pub fn save(&self) -> Result<(), Error> {
        let dir = self.path.parent().ok_or(Error::Storage)?;
        self.write(system_key(dir, self.original.is_none())?)
    }

    fn write(&self, key: RandomizedNonceKey) -> Result<(), Error> {
        let dir = self.path.parent().ok_or(Error::Storage)?;
        let mut buf = Zeroizing::new(serde_json::to_vec(&self.vault).map_err(|_| Error::Storage)?);
        let nonce = key
            .seal_in_place_append_tag(Aad::from(FORMAT), &mut *buf)
            .map_err(|_| Error::Storage)?;
        if buf.len() + AES_256_GCM.nonce_len() > LIMIT {
            return Err(Error::Storage);
        }
        fs::create_dir_all(dir).map_err(|_| Error::Storage)?;
        let mut file = tempfile::NamedTempFile::new_in(dir).map_err(|_| Error::Storage)?;
        file.write_all(nonce.as_ref())
            .and_then(|()| file.write_all(&buf))
            .and_then(|()| file.as_file().sync_all())
            .map_err(|_| Error::Storage)?;
        if read(&self.path)? != self.original {
            return Err(Error::Conflict);
        }
        file.persist(&self.path).map_err(|_| Error::Storage)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::Change;
    use ac_protocol::ProjectId;
    use serde_json::{Value, json};

    fn key() -> RandomizedNonceKey {
        RandomizedNonceKey::new(&AES_256_GCM, &[11; 32]).unwrap()
    }

    fn edit(vault: &mut Vault, value: Value) {
        let change: Change = serde_json::from_value(value).unwrap();
        vault.apply(change).unwrap();
    }

    #[test]
    fn encrypted_round_trip_scope_precedence_and_tamper_rejection() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let mut file = File::open(dir).unwrap();
        let first = ProjectId::generate();
        let second = ProjectId::generate();
        let outside = ProjectId::generate();
        let org = "Private group";
        let vault = &mut file.vault;
        edit(vault, json!({"kind":"create","organization":org}));
        for id in [&first, &second] {
            edit(
                vault,
                json!({"kind":"assign","project_id":id,"organization":org}),
            );
        }
        edit(
            vault,
            json!({"kind":"put","target":{"organization":org},"name":"desk","value":"shared-dummy"}),
        );
        edit(
            vault,
            json!({"kind":"put","target":{"project":first},"name":"desk","value":"private-dummy"}),
        );
        assert!(!vault.snapshot(true).to_string().contains("dummy"));
        file.write(key()).unwrap();
        let bytes = fs::read(&file.path).unwrap();
        for text in ["dummy", "desk", org, first.as_str()] {
            assert!(!String::from_utf8_lossy(&bytes).contains(text));
        }
        let mut loaded = File::load(dir, || Ok(key())).unwrap();
        let vault = &mut loaded.vault;
        assert_eq!(
            vault.resolve(&first, "desk").unwrap().as_str(),
            "private-dummy"
        );
        assert_eq!(
            vault.resolve(&second, "desk").unwrap().as_str(),
            "shared-dummy"
        );
        assert!(vault.resolve(&outside, "desk").is_err());
        edit(
            vault,
            json!({"kind":"delete","target":{"project":first},"name":"desk"}),
        );
        assert_eq!(
            vault.resolve(&first, "desk").unwrap().as_str(),
            "shared-dummy"
        );
        edit(
            vault,
            json!({"kind":"assign","project_id":first,"organization":""}),
        );
        assert!(vault.resolve(&first, "desk").is_err());
        loaded.write(key()).unwrap();
        assert!(matches!(file.write(key()), Err(Error::Conflict)));
        assert!(File::load(dir, || Err(Error::Locked)).is_err());
        assert!(
            File::load(dir, || Ok(
                RandomizedNonceKey::new(&AES_256_GCM, &[12; 32]).unwrap()
            ))
            .is_err()
        );
        let mut damaged = bytes;
        damaged[16] ^= 1;
        fs::write(&file.path, damaged).unwrap();
        assert!(File::load(dir, || Ok(key())).is_err());
    }
}

#[cfg(test)]
mod deployment_tests {
    use super::*;
    use crate::vault::{Change, for_proxy};
    use ac_protocol::ProjectId;
    use serde_json::json;

    #[test]
    fn deployment_credentials_are_write_only_and_ineligible_for_agent_routes() {
        let tmp = tempfile::tempdir().unwrap();
        let project = ProjectId::generate();
        let target = json!({"project":project});
        let mut file = File::open(tmp.path()).unwrap();
        let vault = &mut file.vault;
        let key = "-----BEGIN OPENSSH PRIVATE KEY-----\ndummy-private-key\n-----END OPENSSH PRIVATE KEY-----\n";
        let put = |name: &str, value: &str| {
            serde_json::from_value::<Change>(json!({
                "kind":"put","target":target,"name":name,"value":value
            }))
            .unwrap()
        };
        assert!(vault.apply(put("desk", key)).is_err());
        assert!(vault.apply(put("docr:desk", key)).is_err());
        assert!(vault.apply(put("ssh:desk", "dummy-token")).is_err());
        vault.apply(put("desk", "dummy-token")).unwrap();
        vault.apply(put("ssh:desk", key)).unwrap();
        vault
            .apply(
                serde_json::from_value(json!({
                    "kind":"restrict_to_registry","target":target,"name":"desk"
                }))
                .unwrap(),
            )
            .unwrap();
        assert!(vault.resolve(&project, "desk").is_err());
        assert_eq!(
            vault.resolve(&project, "docr:desk").unwrap().as_str(),
            "dummy-token"
        );
        assert_eq!(vault.resolve(&project, "ssh:desk").unwrap().as_str(), key);
        assert!(!vault.snapshot(true).to_string().contains("dummy"));
        file.write(RandomizedNonceKey::new(&AES_256_GCM, &[13; 32]).unwrap())
            .unwrap();
        assert!(!String::from_utf8_lossy(&fs::read(&file.path).unwrap()).contains("dummy"));
        for name in ["ssh:desk", "docr:desk"] {
            assert!(matches!(
                for_proxy(tmp.path(), &project, &[name]),
                Err(Error::Missing)
            ));
        }
    }
}
