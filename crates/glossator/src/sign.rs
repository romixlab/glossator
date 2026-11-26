//! SSH signatures (SSHSIG, as `ssh-keygen -Y sign` and git make them) and the repository's trusted keys.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use ssh_key::{PublicKey, SshSig};

use crate::Error;

/// SSHSIG namespace of a stamp's signature, so a signature made for git or anything else never counts as one.
pub(crate) const NAMESPACE: &str = "glossator";

/// Start of ssh-keygen's message when a `.pub` names a key that no agent holds and no private file sits beside.
const NOT_IN_AGENT: &str = "No private key found for public key";

/// File in the glossator folder listing who may sign stamps, in ssh-keygen's allowed signers format.
pub(crate) const ALLOWED_SIGNERS: &str = "allowed_signers";

/// Signs `msg` with the key at `key`, through `ssh-keygen -Y sign`: a private key file, or the `.pub` of a key
/// held by ssh-agent. Returns the armored signature.
///
/// # Errors
///
/// [`Error::Tool`] when ssh-keygen is missing or refuses.
pub fn sign(key: &Path, msg: &[u8]) -> Result<String, Error> {
    let tool = || "ssh-keygen -Y sign".to_owned();
    let mut child = Command::new("ssh-keygen")
        .args(["-Y", "sign", "-n", NAMESPACE, "-f"])
        .arg(key)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| Error::Tool {
            tool: tool(),
            detail: e.to_string(),
        })?;
    // ssh-keygen may exit on a missing key before it reads the message: its own error then says more than the
    // broken pipe, so the write's result is looked at only after it exits
    let written = child
        .stdin
        .take()
        .ok_or_else(|| Error::Tool {
            tool: tool(),
            detail: "no stdin".to_owned(),
        })?
        .write_all(msg);
    let out = child.wait_with_output().map_err(|e| Error::Tool {
        tool: tool(),
        detail: e.to_string(),
    })?;
    if !out.status.success() {
        let said = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        let detail = if said.starts_with(NOT_IN_AGENT) {
            format!(
                "{said}: the key is not in ssh-agent; unlock the password manager that holds it, or ssh-add it"
            )
        } else {
            said
        };
        return Err(Error::Tool {
            tool: tool(),
            detail,
        });
    }
    written.map_err(|e| Error::Tool {
        tool: tool(),
        detail: e.to_string(),
    })?;
    String::from_utf8(out.stdout).map_err(|e| Error::Tool {
        tool: tool(),
        detail: e.to_string(),
    })
}

/// The public half of a signing key: the key itself when it ends in `.pub`, else the `.pub` beside it.
///
/// # Errors
///
/// [`Error::Io`] when the file is missing, [`Error::Key`] when it does not parse.
pub(crate) fn public_key(signing_key: &Path) -> Result<PublicKey, Error> {
    let path = if signing_key.extension().is_some_and(|e| e == "pub") {
        signing_key.to_path_buf()
    } else {
        let mut p = signing_key.as_os_str().to_owned();
        p.push(".pub");
        PathBuf::from(p)
    };
    let text = std::fs::read_to_string(&path).map_err(Error::io(&path))?;
    PublicKey::from_openssh(text.trim()).map_err(|source| Error::Key {
        what: path.display().to_string(),
        source,
    })
}

/// One line of an allowed signers file: principals and their key.
#[derive(Clone, Debug)]
pub struct Signer {
    /// Names this key may sign as (`*` matches any).
    pub principals: Vec<String>,
    /// The key.
    pub key: PublicKey,
}

/// Who may sign stamps in a repository.
#[derive(Clone, Debug, Default)]
pub struct Trust {
    signers: Vec<Signer>,
}

/// Why a signature does not count.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    /// Signed by a trusted key under a name that key may use.
    Valid,
    /// The key or name is not in the allowed signers file.
    Untrusted,
    /// The signature does not match the record, or does not parse.
    BadSignature,
}

impl Trust {
    /// Reads an allowed signers file; a missing file trusts nobody.
    ///
    /// Lines are `principals [options] keytype base64 [comment]`; options are skipped.
    ///
    /// # Errors
    ///
    /// [`Error::Io`] when it cannot be read, [`Error::Key`] when a key does not parse.
    pub fn load(path: &Path) -> Result<Self, Error> {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => {
                return Err(Error::Io {
                    path: path.to_path_buf(),
                    source: e,
                });
            }
        };
        let mut signers = Vec::new();
        for (n, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let words: Vec<&str> = line.split_whitespace().collect();
            let Some(at) = words
                .iter()
                .skip(1)
                .position(|w| is_key_type(w))
                .map(|p| p + 1)
            else {
                return Err(Error::Tool {
                    tool: format!("{}:{}", path.display(), n + 1),
                    detail: "no key type on this line".to_owned(),
                });
            };
            let key_text = words[at..words.len().min(at + 2)].join(" ");
            let key = PublicKey::from_openssh(&key_text).map_err(|source| Error::Key {
                what: format!("{}:{}", path.display(), n + 1),
                source,
            })?;
            signers.push(Signer {
                principals: words[0].split(',').map(str::to_owned).collect(),
                key,
            });
        }
        Ok(Self { signers })
    }

    /// Whether `key` may sign as `principal`.
    #[must_use]
    pub fn allows(&self, principal: &str, key: &PublicKey) -> bool {
        self.signers.iter().any(|s| {
            s.key.key_data() == key.key_data()
                && s.principals.iter().any(|p| p == principal || p == "*")
        })
    }

    /// Checks a signature over `msg` by `key` (OpenSSH text) under `principal`.
    #[must_use]
    pub fn verify(&self, principal: &str, key: &str, msg: &[u8], armored: &str) -> Verdict {
        let (Ok(key), Ok(sig)) = (PublicKey::from_openssh(key), SshSig::from_pem(armored)) else {
            return Verdict::BadSignature;
        };
        if sig.public_key() != key.key_data() || key.verify(NAMESPACE, msg, &sig).is_err() {
            return Verdict::BadSignature;
        }
        if self.allows(principal, &key) {
            Verdict::Valid
        } else {
            Verdict::Untrusted
        }
    }
}

fn is_key_type(word: &str) -> bool {
    word.starts_with("ssh-") || word.starts_with("ecdsa-") || word.starts_with("sk-")
}

/// Line for an allowed signers file trusting `key` as `principal`.
#[must_use]
pub(crate) fn allowed_signers_line(principal: &str, key: &PublicKey) -> String {
    let mut key = key.clone();
    key.set_comment("");
    format!(
        "{principal} namespaces=\"{NAMESPACE}\" {}",
        key.to_openssh().unwrap_or_default()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFmi5IJuQnwL7E+LfIc6VLQOerv6FNw71vx74eIjT+ZB test";

    #[test]
    fn allowed_signers_with_options_and_comments_parse() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("allowed_signers");
        std::fs::write(
            &path,
            format!("# who may sign\n\na@x,b@x namespaces=\"glossator\" {KEY}\n"),
        )
        .unwrap();
        let trust = Trust::load(&path).unwrap();
        let key = PublicKey::from_openssh(KEY).unwrap();
        assert!(trust.allows("a@x", &key));
        assert!(trust.allows("b@x", &key));
        assert!(!trust.allows("c@x", &key));
    }

    #[test]
    fn missing_file_trusts_nobody() {
        let trust = Trust::load(Path::new("/nonexistent/allowed_signers")).unwrap();
        assert!(!trust.allows("a@x", &PublicKey::from_openssh(KEY).unwrap()));
    }

    #[test]
    fn written_line_reads_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("allowed_signers");
        let key = PublicKey::from_openssh(KEY).unwrap();
        std::fs::write(&path, allowed_signers_line("a@x", &key)).unwrap();
        assert!(Trust::load(&path).unwrap().allows("a@x", &key));
    }

    #[test]
    fn garbage_signature_is_bad() {
        assert_eq!(
            Trust::default().verify("a@x", KEY, b"msg", "not a signature"),
            Verdict::BadSignature
        );
    }
}
