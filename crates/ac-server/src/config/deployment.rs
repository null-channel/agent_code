//! Manual deployment actions accept names and fixed targets only. No local
//! executable, environment, URL, or shell snippet is supplied by the checkout.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Deployment {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub push: Option<RegistryPush>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ssh: Option<Ssh>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RegistryPush {
    pub secret: String,
    pub image: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Ssh {
    pub secret: String,
    pub user: String,
    pub host: String,
    pub port: u16,
    pub script: String,
}

pub(crate) const REGISTRY: &str = "registry.digitalocean.com";

impl RegistryPush {
    pub fn target(&self) -> Option<(&str, &str)> {
        let (image, tag) = self.image.rsplit_once(':')?;
        let (host, path) = image.split_once('/')?;
        (host == REGISTRY
            && image.len() <= 255
            && path.contains('/')
            && path.split('/').all(|part| {
                part.starts_with(|c: char| c.is_ascii_alphanumeric())
                    && part.ends_with(|c: char| c.is_ascii_alphanumeric())
                    && part.bytes().all(|c| {
                        c.is_ascii_lowercase() || c.is_ascii_digit() || b"._-".contains(&c)
                    })
            })
            && tag.len() <= 128
            && tag.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
            && tag
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c)))
        .then_some((image, tag))
    }
}

impl Deployment {
    pub fn validate(&self) -> Result<(), String> {
        let name = |s: &str| s.len() <= 100 && super::nono::name(s);
        if self.push.is_none() && self.ssh.is_none() {
            return Err("choose at least one deployment action".into());
        }
        if let Some(push) = &self.push
            && (!name(&push.secret) || push.target().is_none())
        {
            return Err(
                "enter a registry secret name and registry.digitalocean.com/registry/image:tag"
                    .into(),
            );
        }
        if let Some(ssh) = &self.ssh
            && (!name(&ssh.secret)
                || !name(&ssh.user)
                || ssh.port == 0
                || ssh.host.len() > 253
                || !ssh.host.split('.').all(name)
                || !ssh.script.strip_prefix('/').is_some_and(|path| {
                    path.split('/').all(|part| {
                        !matches!(part, "" | "." | "..")
                            && part
                                .bytes()
                                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
                    })
                }))
        {
            return Err("enter an SSH key name, user, hostname, port and absolute remote script path without arguments".into());
        }
        Ok(())
    }
}
