//! Windows system calls that std has no API for: owner-only access lists, the user's SID, memory and free disk
//! space, the user's locale. Each `unsafe` block is one Win32 call with its `// SAFETY:` proof.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows_sys::Win32::Foundation::{ERROR_SUCCESS, LocalFree};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, GetNamedSecurityInfoW, SDDL_REVISION_1, SE_FILE_OBJECT, SetNamedSecurityInfoW,
};
use windows_sys::Win32::Security::{
    ACL, DACL_SECURITY_INFORMATION, GetSecurityDescriptorControl, GetSecurityDescriptorDacl, PROTECTED_DACL_SECURITY_INFORMATION,
    PSECURITY_DESCRIPTOR, SE_DACL_PROTECTED,
};

/// Access list of Sténo's folders, in SDDL: protected (nothing inherited from the parent folder),
/// full control for the user (`user_sid`), `SYSTEM` (`SY`) and the administrators (`BA`), passed
/// down to every file and folder inside (`OICI`). The same three as the user's profile folder
/// gives, whatever folder Sténo is pointed at (`STENO_HOME`). The user is named by SID, not as
/// the folder's owner: a folder created from an elevated prompt belongs to the administrators.
pub(crate) fn owner_only_sddl(user_sid: &str) -> String {
    format!("D:P(A;OICI;FA;;;{user_sid})(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)")
}

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(Some(0)).collect()
}

/// A security descriptor allocated by Windows, freed with `LocalFree`.
struct Descriptor(PSECURITY_DESCRIPTOR);

impl Drop for Descriptor {
    #[expect(unsafe_code, reason = "freeing memory Windows allocated is a Win32 call")]
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` was allocated by Windows with `LocalAlloc` (the documented
            // allocator of the functions that fill a `Descriptor`) and is freed only here, once.
            unsafe { LocalFree(self.0) };
        }
    }
}

/// Gives `dir` the owner-only access list ([`owner_only_sddl`]) unless its access list is
/// already protected (set by Sténo before, or on purpose by the user): Windows then passes it
/// down to what the folder holds once, not at every start.
pub(crate) fn make_owner_only(dir: &Path) -> std::io::Result<()> {
    let name = wide(dir.as_os_str());
    if dacl_protected(&name)? {
        return Ok(());
    }
    set_dacl(&name, &owner_only_sddl(&current_user_sid()?))
}

/// SID of the user this process runs as (`S-1-5-21-…`).
#[expect(unsafe_code, reason = "reading the process token is a Win32 call")]
pub(crate) fn current_user_sid() -> std::io::Result<String> {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    /// A token handle, closed on drop.
    struct Token(HANDLE);
    impl Drop for Token {
        #[expect(unsafe_code, reason = "closing a handle is a Win32 call")]
        fn drop(&mut self) {
            // SAFETY: `self.0` is the token handle `OpenProcessToken` opened, closed only here.
            unsafe { CloseHandle(self.0) };
        }
    }

    let mut handle: HANDLE = std::ptr::null_mut();
    // SAFETY: no argument; the pseudo-handle it returns needs no closing.
    let process = unsafe { GetCurrentProcess() };
    // SAFETY: `process` is this process's pseudo-handle; `handle` is valid for writes, and closed
    // by `Token` once opened.
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &raw mut handle) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    let token = Token(handle);
    // TOKEN_USER and the SID it points to (at most 68 bytes), in a buffer aligned for it.
    let mut buf = [0u64; 32];
    let size = u32::try_from(size_of_val(&buf)).unwrap_or(0);
    let mut needed = 0u32;
    // SAFETY: `buf` is writable for `size` bytes and aligned for `TOKEN_USER` (8 bytes); the
    // function writes at most `size` bytes and fails when they do not fit; `needed` is valid for
    // writes.
    if unsafe { GetTokenInformation(token.0, TokenUser, buf.as_mut_ptr().cast(), size, &raw mut needed) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: on success `buf` starts with a `TOKEN_USER` whose SID pointer points into `buf`.
    let sid = unsafe { (*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid };
    let mut text: *mut u16 = std::ptr::null_mut();
    // SAFETY: `sid` is a valid SID (inside `buf`, alive); `text` is valid for writes and receives
    // a NUL-terminated string Windows allocates with `LocalAlloc`, freed below.
    if unsafe { ConvertSidToStringSidW(sid, &raw mut text) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    let mut len = 0;
    loop {
        // SAFETY: `text` is NUL-terminated (above) and no unit past the NUL is reached: `len`
        // stays inside the string.
        let unit = unsafe { text.add(len) };
        // SAFETY: `unit` points inside the string (above), to an initialised UTF-16 unit.
        if unsafe { unit.read() } == 0 {
            break;
        }
        len += 1;
    }
    // SAFETY: the `len` units before the NUL are initialised (above).
    let s = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, len) });
    // SAFETY: `text` was allocated by Windows with `LocalAlloc` and is freed once, here.
    unsafe { LocalFree(text.cast()) };
    Ok(s)
}

/// The folder's access list is protected from inheritance.
#[expect(unsafe_code, reason = "reading a file's security descriptor is a Win32 call")]
fn dacl_protected(name: &[u16]) -> std::io::Result<bool> {
    let mut sd = Descriptor(std::ptr::null_mut());
    // SAFETY: `name` is a NUL-terminated UTF-16 path that outlives the call; the owner, group,
    // DACL and SACL out-pointers may be null when not asked for (only the descriptor is), and
    // `sd.0` is valid for writes. The descriptor Windows allocates is freed by `Descriptor`.
    let status = unsafe {
        GetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &raw mut sd.0,
        )
    };
    if status != ERROR_SUCCESS {
        return Err(std::io::Error::from_raw_os_error(status.cast_signed()));
    }
    let (mut control, mut revision) = (0u16, 0u32);
    // SAFETY: `sd.0` is the valid descriptor returned above; both out-pointers are valid for writes.
    if unsafe { GetSecurityDescriptorControl(sd.0, &raw mut control, &raw mut revision) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(control & SE_DACL_PROTECTED != 0)
}

/// Replaces the access list of `name` with the one of `sddl`, protected from inheritance.
#[expect(unsafe_code, reason = "setting a file's access list is a Win32 call")]
fn set_dacl(name: &[u16], sddl: &str) -> std::io::Result<()> {
    let text = wide(OsStr::new(sddl));
    let mut sd = Descriptor(std::ptr::null_mut());
    // SAFETY: `text` is a NUL-terminated UTF-16 string that outlives the call, `sd.0` is valid for
    // writes and the size out-pointer may be null. The descriptor is freed by `Descriptor`.
    if unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(text.as_ptr(), SDDL_REVISION_1, &raw mut sd.0, std::ptr::null_mut()) }
        == 0
    {
        return Err(std::io::Error::last_os_error());
    }
    let (mut present, mut defaulted) = (0, 0);
    let mut dacl: *mut ACL = std::ptr::null_mut();
    // SAFETY: `sd.0` is the valid descriptor built above; the out-pointers are valid for writes.
    // `dacl` points into `sd`, which lives until the end of this function.
    if unsafe { GetSecurityDescriptorDacl(sd.0, &raw mut present, &raw mut dacl, &raw mut defaulted) } == 0 || present == 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `name` is a NUL-terminated UTF-16 path that outlives the call; `dacl` is a valid
    // access list (inside `sd`, alive); owner, group and SACL are not changed (null).
    let status = unsafe {
        SetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            dacl,
            std::ptr::null(),
        )
    };
    if status != ERROR_SUCCESS {
        return Err(std::io::Error::from_raw_os_error(status.cast_signed()));
    }
    Ok(())
}

/// The access list of `path` in SDDL (`D:P(A;OICI;FA;;;OW)…`), for the tests.
#[cfg(test)]
#[expect(unsafe_code, reason = "reading a file's security descriptor is a Win32 call")]
pub(crate) fn dacl_sddl(path: &Path) -> std::io::Result<String> {
    use windows_sys::Win32::Security::Authorization::ConvertSecurityDescriptorToStringSecurityDescriptorW;
    let name = wide(path.as_os_str());
    let mut sd = Descriptor(std::ptr::null_mut());
    // SAFETY: as in `dacl_protected`.
    let status = unsafe {
        GetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &raw mut sd.0,
        )
    };
    if status != ERROR_SUCCESS {
        return Err(std::io::Error::from_raw_os_error(status.cast_signed()));
    }
    let mut text: *mut u16 = std::ptr::null_mut();
    let mut len = 0u32;
    // SAFETY: `sd.0` is the valid descriptor returned above; `text` and `len` are valid for
    // writes. Windows allocates `text` with `LocalAlloc`; it is freed below.
    if unsafe {
        ConvertSecurityDescriptorToStringSecurityDescriptorW(sd.0, SDDL_REVISION_1, DACL_SECURITY_INFORMATION, &raw mut text, &raw mut len)
    } == 0
    {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: on success `text` points to `len` UTF-16 units (the terminating NUL included).
    let units = unsafe { std::slice::from_raw_parts(text, usize::try_from(len).unwrap_or(0)) };
    let s = String::from_utf16_lossy(units).trim_end_matches('\0').to_string();
    // SAFETY: `text` was allocated by Windows with `LocalAlloc` and is freed once, here.
    unsafe { LocalFree(text.cast()) };
    Ok(s)
}

/// Total physical memory in bytes (`GlobalMemoryStatusEx`).
#[expect(unsafe_code, reason = "reading the memory size is a Win32 call")]
pub(crate) fn total_memory_bytes() -> Option<u64> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: `MEMORYSTATUSEX` is a plain C struct of integers: all zeroes is a valid value.
    let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    status.dwLength = u32::try_from(size_of::<MEMORYSTATUSEX>()).ok()?;
    // SAFETY: `status` is valid for writes and its `dwLength` is set, as the function requires.
    (unsafe { GlobalMemoryStatusEx(&raw mut status) } != 0).then_some(status.ullTotalPhys)
}

/// Bytes free for this user on the volume holding `dir` (`GetDiskFreeSpaceExW`, quotas included).
#[expect(unsafe_code, reason = "reading the free disk space is a Win32 call")]
pub(crate) fn available_bytes(dir: &Path) -> Option<u64> {
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let name = wide(dir.as_os_str());
    let mut free = 0u64;
    // SAFETY: `name` is a NUL-terminated UTF-16 path that outlives the call; `free` is valid for
    // writes and the two totals not asked for may be null.
    let ok = unsafe { GetDiskFreeSpaceExW(name.as_ptr(), &raw mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
    (ok != 0).then_some(free)
}

/// The user's locale name (`fr-FR`, `en-US`…), `GetUserDefaultLocaleName`.
#[expect(unsafe_code, reason = "reading the user's locale is a Win32 call")]
pub(crate) fn user_locale_name() -> Option<String> {
    use windows_sys::Win32::Globalization::GetUserDefaultLocaleName;
    // LOCALE_NAME_MAX_LENGTH, NUL included.
    let mut buf = [0u16; 85];
    // SAFETY: `buf` is writable for its whole length, which is passed as the capacity in UTF-16
    // units; the function writes at most that many, NUL included, and returns how many.
    let n = unsafe { GetUserDefaultLocaleName(buf.as_mut_ptr(), 85) };
    let n = usize::try_from(n).ok().filter(|&n| n > 1)?;
    Some(String::from_utf16_lossy(&buf[..n - 1]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_made_private_has_the_owner_only_access_list_and_passes_it_down() {
        // The temporary folder of a test is under the user's profile, which grants other
        // entries too (and Windows runners' temp folders inherit more): the protected list
        // replaces them.
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("data");
        crate::paths::create_private_dir(&dir).unwrap();
        let me = current_user_sid().unwrap();
        assert!(me.starts_with("S-1-5-"), "{me}");
        let (flags, list) = entries(&dacl_sddl(&dir).unwrap());
        assert!(flags.contains('P'), "protected: {flags}");
        // Windows writes a well-known account by its alias (`LA` for the built-in Administrator,
        // which runs CI), any other by its SID.
        let me = list.first().and_then(|e| e.rsplit(';').next()).unwrap_or_default().trim_end_matches(')').to_string();
        assert!(me == current_user_sid().unwrap() || (me.len() == 2 && me.chars().all(|c| c.is_ascii_uppercase())), "{list:?}");
        assert_eq!(list, [format!("(A;OICI;FA;;;{me})"), "(A;OICI;FA;;;SY)".into(), "(A;OICI;FA;;;BA)".into()]);
        // Files written there inherit it: the same three entries only, marked inherited (`ID`).
        let file = dir.join("steno.db");
        crate::paths::write_private(&file, b"x").unwrap();
        let (_, list) = entries(&dacl_sddl(&file).unwrap());
        assert_eq!(list, [format!("(A;ID;FA;;;{me})"), "(A;ID;FA;;;SY)".into(), "(A;ID;FA;;;BA)".into()]);
        // A folder whose list the user protected on purpose is left as it is.
        let own = d.path().join("own");
        std::fs::create_dir(&own).unwrap();
        set_dacl(&wide(own.as_os_str()), &format!("D:P(A;OICI;FA;;;{})", current_user_sid().unwrap())).unwrap();
        crate::paths::create_private_dir(&own).unwrap();
        assert_eq!(entries(&dacl_sddl(&own).unwrap()).1, [format!("(A;OICI;FA;;;{me})")]);
    }

    /// The control flags (`P`, `AI`…) and the entries of an SDDL access list (`D:PAI(…)(…)`).
    fn entries(sddl: &str) -> (String, Vec<String>) {
        let body = sddl.strip_prefix("D:").unwrap_or_else(|| panic!("{sddl}"));
        let (flags, list) = body.split_at(body.find('(').unwrap_or(body.len()));
        (flags.to_string(), list.split_inclusive(')').map(String::from).collect())
    }

    #[test]
    fn memory_disk_and_locale_are_read() {
        assert!(total_memory_bytes().is_some_and(|b| b > 512 * 1024 * 1024));
        assert!(available_bytes(&std::env::temp_dir()).is_some_and(|b| b > 0));
        assert!(available_bytes(&std::env::temp_dir().join("steno-no-such-folder")).is_none());
        let locale = user_locale_name().unwrap();
        assert!(locale.len() >= 2 && locale.is_ascii(), "{locale}");
    }
}
