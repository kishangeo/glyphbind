//! Security policies (Acrobat's Protect → Security Policies): named, saved sets of
//! protection settings (passwords or recipient certificates, plus permissions), applied
//! in one step to a document, a Batch run or a command. Saved passwords are encrypted
//! with Windows data protection (DPAPI) for the current user, never stored as plain
//! text; a policy can instead ask for its passwords each time it is applied.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{GlyphbindError, Result};
use crate::security::{Permissions, Protection};

fn bad(msg: impl Into<String>) -> GlyphbindError {
    GlyphbindError::InvalidArgument(msg.into())
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    s.len().is_multiple_of(2).then(|| (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()).flatten()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum PolicyKind {
    /// Password protection. `saved` holds the passwords encrypted for this Windows user
    /// (hex); None = asked for when the policy is applied.
    Password { saved: Option<String> },
    /// Encryption for these certificates (DER, hex).
    Certificates { recipients: Vec<String> },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Policy {
    pub name: String,
    pub kind: PolicyKind,
    pub permissions: Permissions,
}

#[cfg(windows)]
fn dpapi(data: &[u8], protect: bool) -> Result<Vec<u8>> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB};
    let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    let ok = unsafe {
        if protect {
            CryptProtectData(&input, std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        } else {
            CryptUnprotectData(&input, std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        }
    };
    if ok == 0 || out.pbData.is_null() {
        return Err(bad(if protect { "Windows could not protect the passwords" } else { "The saved passwords cannot be read (saved by another Windows user or computer): save the policy again" }));
    }
    let bytes = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec() };
    unsafe { LocalFree(out.pbData as _) };
    Ok(bytes)
}

#[cfg(not(windows))]
fn dpapi(_: &[u8], _: bool) -> Result<Vec<u8>> {
    Err(bad("Saving passwords in a policy is only possible on Windows (it uses Windows' data protection); let the policy ask for them instead"))
}

impl Policy {
    /// A password policy. With `remember`, the passwords are saved (protected for this
    /// Windows user); otherwise they are asked for each time.
    pub fn password(name: &str, user: &str, owner: &str, permissions: Permissions, remember: bool) -> Result<Policy> {
        if user.is_empty() && owner.is_empty() {
            return Err(bad("Enter an open password, a permissions password, or both"));
        }
        let saved = if remember {
            let plain = serde_json::to_vec(&(user, owner)).map_err(|e| bad(e.to_string()))?;
            Some(hex(&dpapi(&plain, true)?))
        } else {
            None
        };
        Policy::named(name, PolicyKind::Password { saved }, permissions)
    }

    /// A certificate-encryption policy for these recipients (DER certificates).
    pub fn certificates(name: &str, recipients: &[Vec<u8>], permissions: Permissions) -> Result<Policy> {
        if recipients.is_empty() {
            return Err(bad("Add at least one certificate"));
        }
        Policy::named(name, PolicyKind::Certificates { recipients: recipients.iter().map(|r| hex(r)).collect() }, permissions)
    }

    fn named(name: &str, kind: PolicyKind, permissions: Permissions) -> Result<Policy> {
        let name = name.trim();
        if name.is_empty() {
            return Err(bad("Give the policy a name"));
        }
        Ok(Policy { name: name.to_string(), kind, permissions })
    }

    /// Whether applying it needs passwords typed in.
    pub fn asks_for_passwords(&self) -> bool {
        matches!(self.kind, PolicyKind::Password { saved: None })
    }

    /// One line for lists, e.g. "Passwords (saved) · print, copy".
    pub fn summary(&self) -> String {
        let p = &self.permissions;
        let allowed: Vec<&str> = [(p.print, "print"), (p.copy, "copy"), (p.modify, "edit"), (p.annotate, "comment"), (p.fill_forms, "fill forms"), (p.assemble, "pages")].iter().filter(|(on, _)| *on).map(|(_, n)| *n).collect();
        let kind = match &self.kind {
            PolicyKind::Password { saved: Some(_) } => "Passwords (saved)".to_string(),
            PolicyKind::Password { saved: None } => "Passwords (asked each time)".to_string(),
            PolicyKind::Certificates { recipients } => {
                let names: Vec<String> = recipients.iter().filter_map(|r| unhex(r)).map(|d| crate::certsec::certificate_name(&d)).collect();
                format!("Certificates: {}", names.join(", "))
            }
        };
        format!("{kind} · allows {}", if allowed.is_empty() { "nothing".to_string() } else { allowed.join(", ") })
    }

    /// The protection to save a document with. `typed` gives (open, permissions)
    /// passwords for a policy that asks for them.
    pub fn protection(&self, typed: Option<(&str, &str)>) -> Result<Protection> {
        match &self.kind {
            PolicyKind::Certificates { recipients } => Ok(Protection {
                permissions: self.permissions,
                recipients: recipients.iter().map(|r| unhex(r).ok_or_else(|| bad("The policy file is damaged"))).collect::<Result<_>>()?,
                ..Default::default()
            }),
            PolicyKind::Password { saved } => {
                let (user, owner) = match (saved, typed) {
                    (Some(blob), _) => {
                        let plain = dpapi(&unhex(blob).ok_or_else(|| bad("The policy file is damaged"))?, false)?;
                        serde_json::from_slice::<(String, String)>(&plain).map_err(|_| bad("The policy file is damaged"))?
                    }
                    (None, Some((u, o))) if !u.is_empty() || !o.is_empty() => (u.to_string(), o.to_string()),
                    (None, _) => return Err(bad(format!("Policy \"{}\" asks for its passwords: type them first", self.name))),
                };
                Ok(Protection { user_password: user, owner_password: owner, permissions: self.permissions, recipients: vec![] })
            }
        }
    }
}

/// Where policies are kept: %APPDATA%\Glyphbind\policies.json.
pub fn policies_path() -> PathBuf {
    crate::data_dir().join("policies.json")
}

/// The saved policies (none if the file is missing or unreadable).
pub fn load_policies(path: &Path) -> Vec<Policy> {
    std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Adds or replaces (by name) a policy in the file.
pub fn save_policy(path: &Path, policy: Policy) -> Result<()> {
    let mut all = load_policies(path);
    all.retain(|p| !p.name.eq_ignore_ascii_case(&policy.name));
    all.push(policy);
    all.sort_by_key(|p| p.name.to_lowercase());
    write(path, &all)
}

pub fn remove_policy(path: &Path, name: &str) -> Result<()> {
    let mut all = load_policies(path);
    let before = all.len();
    all.retain(|p| !p.name.eq_ignore_ascii_case(name));
    if all.len() == before {
        return Err(bad(format!("No policy called {name}")));
    }
    write(path, &all)
}

fn write(path: &Path, all: &[Policy]) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, serde_json::to_vec_pretty(all).map_err(|e| bad(e.to_string()))?)?;
    Ok(())
}

/// The policy called `name` in the user's policy file.
pub fn find_policy(name: &str) -> Result<Policy> {
    load_policies(&policies_path()).into_iter().find(|p| p.name.eq_ignore_ascii_case(name.trim())).ok_or_else(|| bad(format!("No security policy called {name}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policies_round_trip_and_keep_passwords_secret() {
        let file = std::env::temp_dir().join(format!("glyphbind-policies-{}.json", std::process::id()));
        let perms = Permissions { print: true, copy: false, modify: false, annotate: true, fill_forms: true, assemble: false };
        #[cfg(windows)]
        save_policy(&file, Policy::password("Lab drafts", "open-sesame-42", "owner-99", perms, true).unwrap()).unwrap();
        save_policy(&file, Policy::password("Ask me", "x", "", perms, false).unwrap()).unwrap();
        let id = crate::sign::DigitalId::create("Supervisor", "", "").unwrap();
        save_policy(&file, Policy::certificates("Supervisor only", &[id.certificate_der()], perms).unwrap()).unwrap();

        let text = std::fs::read_to_string(&file).unwrap();
        assert!(!text.contains("open-sesame-42") && !text.contains("owner-99"), "passwords must not be readable in the file");
        let all = load_policies(&file);
        #[cfg(windows)]
        {
            let lab = all.iter().find(|p| p.name == "Lab drafts").unwrap();
            let p = lab.protection(None).unwrap();
            assert_eq!((p.user_password.as_str(), p.owner_password.as_str()), ("open-sesame-42", "owner-99"));
            assert_eq!(p.permissions, perms);
            assert!(lab.summary().starts_with("Passwords (saved) · allows print, comment, fill forms"), "{}", lab.summary());
        }
        let ask = all.iter().find(|p| p.name == "Ask me").unwrap();
        assert!(ask.asks_for_passwords() && ask.protection(None).is_err());
        assert_eq!(ask.protection(Some(("typed", ""))).unwrap().user_password, "typed");
        let cert = all.iter().find(|p| p.name == "Supervisor only").unwrap().protection(None).unwrap();
        assert_eq!(cert.recipients, vec![id.certificate_der()]);

        // Applied through a save, the policy really protects the file.
        let mut s = crate::DocumentSession::from_document(crate::pages::blank_document(100.0, 100.0));
        s.protection = Some(cert);
        let out = file.with_extension("pdf");
        s.save_as(&out).unwrap();
        assert!(crate::certsec::is_certificate_encrypted(&std::fs::read(&out).unwrap()));

        remove_policy(&file, "ask me").unwrap();
        assert!(remove_policy(&file, "ask me").is_err());
        assert!(Policy::password(" ", "a", "", perms, false).is_err());
        std::fs::remove_file(&file).ok();
        std::fs::remove_file(&out).ok();
    }
}
