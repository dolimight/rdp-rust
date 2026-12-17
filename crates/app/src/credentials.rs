//! Asking for user names and passwords, and keeping them in Windows Credential Manager.

use rdp_rust_core::settings::split_user;
use windows::Win32::Security::Credentials::{
    CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredFree, CredReadW, CredWriteW,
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

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Computer,
    Gateway,
}

impl Kind {
    fn target(self, host: &str) -> String {
        let kind = match self {
            Self::Computer => "computer",
            Self::Gateway => "gateway",
        };
        format!("rdp-rust/{kind}/{}", host.to_ascii_lowercase())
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
    let answer = show(Prompt {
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
    (answer.button == Some(1)).then(|| (Login::new(&answer.user, answer.password), answer.checked))
}

/// Overwrites a secret in a way the compiler may not remove.
fn wipe<T: Default + Copy>(secret: &mut [T]) {
    for item in secret {
        // SAFETY: `item` is a valid reference.
        unsafe { std::ptr::write_volatile(item, T::default()) };
    }
}
