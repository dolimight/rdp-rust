//! Asking for user names and passwords, and keeping them in Windows Credential Manager.

use rdp_rust_core::settings::split_user;
use windows::Win32::Security::Credentials::{
    CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredEnumerateW,
    CredFree, CredReadW, CredWriteW,
};
use windows::core::{PCWSTR, PWSTR};

use crate::dialog::{Answer, Icon, Prompt};
use crate::win::{from_wide, wide};

/// Deliberately without `Debug`, so that a password cannot end up in a log.
#[derive(Clone, Default)]
pub struct Login {
    pub user: String,
    pub domain: String,
    pub password: String,
}

impl Login {
    /// `DOMAIN\user`, or the bare user name.
    pub fn full_user(&self) -> String {
        if self.domain.is_empty() || self.user.contains('@') {
            self.user.clone()
        } else {
            format!("{}\\{}", self.domain, self.user)
        }
    }

    fn new(user: &str, password: String) -> Self {
        let (user, domain) = split_user(user, "");
        Self {
            user,
            domain,
            password,
        }
    }
}

impl Drop for Login {
    fn drop(&mut self) {
        // SAFETY: clearing the underlying UTF-8 bytes to zero keeps valid UTF-8.
        unsafe { wipe(self.password.as_bytes_mut()) };
        self.password.clear();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Computer,
    Gateway,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedLogin {
    pub kind: Kind,
    pub host: String,
    pub user: String,
}

impl Kind {
    fn target(self, host: &str) -> String {
        let kind = match self {
            Self::Computer => "computer",
            Self::Gateway => "gateway",
        };
        format!(
            "{}/{kind}/{}",
            crate::win::CREDENTIAL_PREFIX,
            host.to_ascii_lowercase()
        )
    }
}

/// The saved login: this program's own, or a generic one that `cmdkey` stored for `mstsc`.
pub fn load(kind: Kind, host: &str) -> Option<Login> {
    read(&kind.target(host)).or_else(|| {
        (kind == Kind::Computer)
            .then(|| read(&format!("TERMSRV/{host}")))
            .flatten()
    })
}

fn read(target: &str) -> Option<Login> {
    let target = wide(target);
    let mut credential = std::ptr::null_mut::<CREDENTIALW>();
    // SAFETY: on success Windows returns one credential, which is copied before it is freed.
    unsafe {
        CredReadW(
            PCWSTR(target.as_ptr()),
            CRED_TYPE_GENERIC,
            None,
            &mut credential,
        )
        .ok()?;
        let found = &*credential;
        let user = found.UserName.to_string().unwrap_or_default();
        let blob: &[u8] = match found.CredentialBlobSize {
            0 => &[],
            size => std::slice::from_raw_parts(found.CredentialBlob, size as usize),
        };
        let units: Vec<u16> = blob
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        let login = Login::new(&user, from_wide(&units));
        CredFree(credential.cast());
        (!login.user.is_empty() && !login.password.is_empty()).then_some(login)
    }
}

pub fn save(kind: Kind, host: &str, login: &Login) -> windows::core::Result<()> {
    let mut target = wide(&kind.target(host));
    let mut user = wide(&login.full_user());
    let mut blob: Vec<u8> = login
        .password
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let credential = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(target.as_mut_ptr()),
        CredentialBlobSize: blob.len() as u32,
        CredentialBlob: blob.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        UserName: PWSTR(user.as_mut_ptr()),
        ..Default::default()
    };
    // SAFETY: the buffers outlive the call, which only reads them.
    let result = unsafe { CredWriteW(&credential, 0) };
    wipe(&mut blob);
    result
}

pub fn delete(kind: Kind, host: &str) -> windows::core::Result<()> {
    let target = wide(&kind.target(host));
    // SAFETY: `target` outlives the call.
    unsafe { CredDeleteW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, None) }
}

/// Lists logins saved by this build in Windows Credential Manager (never returns passwords).
pub fn list_saved() -> Vec<SavedLogin> {
    let filter = wide(&format!("{}/*", crate::win::CREDENTIAL_PREFIX));
    let mut count = 0u32;
    let mut list: *mut *mut CREDENTIALW = std::ptr::null_mut();
    // SAFETY: Windows allocates `list` on success, which is freed below via `CredFree`.
    let ok =
        unsafe { CredEnumerateW(PCWSTR(filter.as_ptr()), None, &mut count, &mut list).is_ok() };
    if !ok || list.is_null() {
        return Vec::new();
    }
    let computer_prefix = format!("{}/computer/", crate::win::CREDENTIAL_PREFIX);
    let gateway_prefix = format!("{}/gateway/", crate::win::CREDENTIAL_PREFIX);
    let mut saved = Vec::new();
    // SAFETY: `list` contains `count` valid credential pointers until `CredFree`.
    unsafe {
        let entries = std::slice::from_raw_parts(list, count as usize);
        for &entry in entries {
            if entry.is_null() {
                continue;
            }
            let cred = &*entry;
            let target = cred.TargetName.to_string().unwrap_or_default();
            let user = cred.UserName.to_string().unwrap_or_default();
            if let Some(host) = target.strip_prefix(&computer_prefix) {
                saved.push(SavedLogin {
                    kind: Kind::Computer,
                    host: host.to_owned(),
                    user,
                });
            } else if let Some(host) = target.strip_prefix(&gateway_prefix) {
                saved.push(SavedLogin {
                    kind: Kind::Gateway,
                    host: host.to_owned(),
                    user,
                });
            }
        }
        CredFree(list.cast());
    }
    saved.sort_by(|a, b| {
        a.host
            .cmp(&b.host)
            .then_with(|| (a.kind as u8).cmp(&(b.kind as u8)))
    });
    saved
}

pub struct Question<'a> {
    pub kind: Kind,
    pub host: &'a str,
    /// Filled in when the prompt opens.
    pub user: &'a str,
    pub may_save: bool,
    /// The previous attempt was refused.
    pub refused: bool,
}

/// Asks for a login with a dialog that `show` shows. Returns it and whether to save it.
pub fn ask(question: &Question<'_>, show: impl FnOnce(Prompt) -> Answer) -> Option<(Login, bool)> {
    let mut answer = show(Prompt {
        icon: Icon::Key,
        heading: match question.kind {
            Kind::Computer => format!("Sign in to {}", question.host),
            Kind::Gateway => format!("Sign in to the gateway {}", question.host),
        },
        text: if question.refused {
            "The user name or password was not accepted.".into()
        } else {
            String::new()
        },
        code: None,
        table: &[],
        user: Some(question.user.to_owned()),
        checkbox: question.may_save.then_some("Remember this login"),
        buttons: &["Cancel", "Sign in"],
        default: 1,
    });
    (answer.button == Some(1)).then(|| {
        (
            Login::new(&answer.user, std::mem::take(&mut answer.password)),
            answer.checked,
        )
    })
}

/// Overwrites a secret in a way the compiler may not remove.
pub(crate) fn wipe<T: Default + Copy>(secret: &mut [T]) {
    for item in secret {
        // SAFETY: `item` is a valid reference.
        unsafe { std::ptr::write_volatile(item, T::default()) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wipe_zeroes_bytes() {
        let mut secret = *b"s3cr3t!";
        wipe(&mut secret);
        assert_eq!(secret, [0; 7]);
    }
}
