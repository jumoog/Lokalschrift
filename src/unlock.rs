//! Asking who's there before the window shows anything: Windows Hello's PIN, fingerprint or face, or
//! the Windows password where Hello isn't set up or can't be used, as over Remote Desktop.
//!
//! Windows does the asking. Lokalschrift never stores any of this. It only holds a typed password for long
//! enough to ask Windows whether it's right, and it has to belong to the account Lokalschrift runs as.
//!
//! This keeps out someone at an unlocked computer. It isn't what protects the data on disk, which is
//! the encryption's job, and it doesn't stop a program running as this user.

use crate::wide;
use anyhow::{Result, bail};
use windows::Security::Credentials::UI::{
    UserConsentVerificationResult, UserConsentVerifier, UserConsentVerifierAvailability,
};
use windows::Win32::Foundation::HWND as ComWindow;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree};
use windows::Win32::System::WinRT::IUserConsentVerifierInterop;
use windows::core::HSTRING;
use windows_future::IAsyncOperation;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HWND};
use windows_sys::Win32::Security::Credentials::{
    CRED_PACK_PROTECTED_CREDENTIALS, CREDUI_INFOW, CREDUIWIN_ENUMERATE_CURRENT_USER,
    CredUIPromptForWindowsCredentialsW, CredUnPackAuthenticationBufferW,
};
use windows_sys::Win32::Security::{
    EqualSid, GetTokenInformation, LOGON32_LOGON_INTERACTIVE, LOGON32_PROVIDER_DEFAULT, LogonUserW,
    TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows_sys::Win32::UI::WindowsAndMessaging::SetForegroundWindow;

const REASON: &str = "Bestätige, dass du es bist, um Lokalschrift zu öffnen.";
const ERROR_CANCELLED: u32 = 1223;
const MAX_NAME: usize = 514;
const MAX_PASSWORD: usize = 513;

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Verified,
    /// The user cancelled, or didn't get through. Nothing more to say about it.
    Declined,
    /// Something to tell the user.
    Problem(String),
}

/// What Hello's answer means. Nothing if Hello can't do this, so the password should be asked instead.
fn hello_outcome(result: UserConsentVerificationResult) -> Option<Outcome> {
    match result {
        UserConsentVerificationResult::Verified => Some(Outcome::Verified),
        UserConsentVerificationResult::Canceled
        | UserConsentVerificationResult::RetriesExhausted => Some(Outcome::Declined),
        _ => None,
    }
}

/// Whether Windows Hello is ready to use here, for checking this works on a machine.
pub fn hello_available() -> Result<bool> {
    // SAFETY: setting up this thread. Being set up already isn't a problem.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    Ok(UserConsentVerifier::CheckAvailabilityAsync()?.join()?
        == UserConsentVerifierAvailability::Available)
}

fn ask_hello(owner: isize) -> Result<Option<Outcome>> {
    if !hello_available()? {
        return Ok(None);
    }
    let interop = windows::core::factory::<UserConsentVerifier, IUserConsentVerifierInterop>()?;
    // SAFETY: `owner` is a window of this program, which lives as long as the program.
    let operation: IAsyncOperation<UserConsentVerificationResult> = unsafe {
        interop
            .RequestVerificationForWindowAsync(ComWindow(owner as *mut _), &HSTRING::from(REASON))?
    };
    Ok(hello_outcome(operation.join()?))
}

/// An account as a credential dialog gives it, as its domain and its name.
fn split_account(account: &str) -> (&str, &str) {
    account.split_once('\\').unwrap_or(("", account))
}

fn text_of(units: &[u16]) -> String {
    let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

/// Overwrite secrets in a way the compiler can't leave out.
fn wipe<T: Default>(values: &mut [T]) {
    for value in values {
        // SAFETY: `value` is a valid, exclusive reference.
        unsafe { std::ptr::write_volatile(value, T::default()) };
    }
}

/// The account a token belongs to, as the bytes holding its security identifier.
///
/// # Safety
/// `token` has to be a valid token handle.
unsafe fn token_user(token: HANDLE) -> Option<Vec<u64>> {
    let mut size = 0;
    // SAFETY: asking for the size, with no buffer.
    unsafe { GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut size) };
    let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
    // SAFETY: the buffer has the size just reported, and is aligned for TOKEN_USER.
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            buffer.as_mut_ptr().cast(),
            size,
            &mut size,
        )
    };
    (ok != 0).then_some(buffer)
}

/// Whether this password logs on as the account Lokalschrift itself is running as. Another account's password
/// doesn't count, even if it's right.
fn is_this_users_password(account: &str, domain: &str, password: &[u16]) -> bool {
    let (from_account, name) = split_account(account);
    let domain = if domain.is_empty() {
        from_account
    } else {
        domain
    };
    let (name, domain) = (wide(name), wide(domain));
    let mut logged_on: HANDLE = std::ptr::null_mut();
    let mut current: HANDLE = std::ptr::null_mut();
    // SAFETY: the strings are NUL-terminated, the handles are written by these calls and closed here,
    // and the identifiers compared are inside buffers that outlive the comparison.
    unsafe {
        if LogonUserW(
            name.as_ptr(),
            if domain.len() > 1 {
                domain.as_ptr()
            } else {
                std::ptr::null()
            },
            password.as_ptr(),
            LOGON32_LOGON_INTERACTIVE,
            LOGON32_PROVIDER_DEFAULT,
            &mut logged_on,
        ) == 0
        {
            return false;
        }
        let mut same = false;
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut current) != 0 {
            if let (Some(theirs), Some(ours)) = (token_user(logged_on), token_user(current)) {
                let their_user = theirs.as_ptr().cast::<TOKEN_USER>();
                let our_user = ours.as_ptr().cast::<TOKEN_USER>();
                same = EqualSid((*their_user).User.Sid, (*our_user).User.Sid) != 0;
            }
            CloseHandle(current);
        }
        CloseHandle(logged_on);
        same
    }
}

fn ask_password(owner: isize) -> Result<Outcome> {
    let (caption, message) = (wide("Lokalschrift"), wide(REASON));
    let info = CREDUI_INFOW {
        cbSize: size_of::<CREDUI_INFOW>() as u32,
        hwndParent: owner as HWND,
        pszMessageText: message.as_ptr(),
        pszCaptionText: caption.as_ptr(),
        hbmBanner: std::ptr::null_mut(),
    };
    let mut package = 0u32;
    let mut packed: *mut core::ffi::c_void = std::ptr::null_mut();
    let mut packed_size = 0u32;
    // SAFETY: the structures are valid for the call, and it allocates what it returns.
    let status = unsafe {
        CredUIPromptForWindowsCredentialsW(
            &info,
            0,
            &mut package,
            std::ptr::null(),
            0,
            &mut packed,
            &mut packed_size,
            std::ptr::null_mut(),
            CREDUIWIN_ENUMERATE_CURRENT_USER,
        )
    };
    if status == ERROR_CANCELLED {
        return Ok(Outcome::Declined);
    }
    if status != 0 {
        bail!("Windows konnte nicht nach deinem Passwort fragen (Fehler {status}).");
    }
    let mut account = vec![0u16; MAX_NAME];
    let mut domain = vec![0u16; MAX_NAME];
    let mut password = vec![0u16; MAX_PASSWORD];
    let (mut account_size, mut domain_size, mut password_size) =
        (MAX_NAME as u32, MAX_NAME as u32, MAX_PASSWORD as u32);
    // SAFETY: `packed` holds `packed_size` bytes, each buffer has the size passed with it, and `packed`
    // is wiped and freed here, once.
    let unpacked = unsafe {
        let unpacked = CredUnPackAuthenticationBufferW(
            CRED_PACK_PROTECTED_CREDENTIALS,
            packed,
            packed_size,
            account.as_mut_ptr(),
            &mut account_size,
            domain.as_mut_ptr(),
            &mut domain_size,
            password.as_mut_ptr(),
            &mut password_size,
        ) != 0;
        wipe(std::slice::from_raw_parts_mut(
            packed.cast::<u8>(),
            packed_size as usize,
        ));
        CoTaskMemFree(Some(packed));
        unpacked
    };
    let right =
        unpacked && is_this_users_password(&text_of(&account), &text_of(&domain), &password);
    wipe(&mut password);
    Ok(if right {
        Outcome::Verified
    } else {
        Outcome::Problem("Das war nicht das Passwort dieses Windows-Kontos.".to_string())
    })
}

/// Ask who's there, on a thread that can wait, since this waits for the user.
pub fn verify(owner: isize) -> Outcome {
    // SAFETY: `owner` is a window of this program. If Windows refuses, the prompt just opens behind.
    unsafe { SetForegroundWindow(owner as HWND) };
    if let Ok(Some(outcome)) = ask_hello(owner) {
        return outcome;
    }
    ask_password(owner).unwrap_or_else(|error| Outcome::Problem(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hello_answers_mean_what_they_should() {
        assert_eq!(
            hello_outcome(UserConsentVerificationResult::Verified),
            Some(Outcome::Verified)
        );
        for declined in [
            UserConsentVerificationResult::Canceled,
            UserConsentVerificationResult::RetriesExhausted,
        ] {
            assert_eq!(hello_outcome(declined), Some(Outcome::Declined));
        }
        // These fall back to the password, and never count as verified.
        for unusable in [
            UserConsentVerificationResult::DeviceNotPresent,
            UserConsentVerificationResult::NotConfiguredForUser,
            UserConsentVerificationResult::DisabledByPolicy,
            UserConsentVerificationResult::DeviceBusy,
        ] {
            assert_eq!(hello_outcome(unusable), None);
        }
    }

    #[test]
    fn accounts_are_split_into_domain_and_name() {
        assert_eq!(split_account(r"PC\kim"), ("PC", "kim"));
        assert_eq!(
            split_account(r"MicrosoftAccount\kim@example.com"),
            ("MicrosoftAccount", "kim@example.com")
        );
        assert_eq!(split_account("kim@example.com"), ("", "kim@example.com"));
    }

    #[test]
    fn a_wrong_password_doesnt_count() {
        let password = wide("certainly-not-the-password");
        assert!(!is_this_users_password(
            "lokalschrift-no-such-account",
            "",
            &password
        ));
    }

    #[test]
    fn secrets_are_overwritten() {
        let mut secret = wide("geheim");
        wipe(&mut secret);
        assert!(secret.iter().all(|&unit| unit == 0));
    }
}
