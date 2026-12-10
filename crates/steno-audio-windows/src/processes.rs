//! The running processes (Toolhelp snapshot): id, parent id and executable name, for the call
//! apps' root processes (`targets.rs`).

use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};

use crate::targets::ProcEntry;

/// `PROCESSENTRY32W::dwSize`, which the API requires to be set before the first call.
#[expect(clippy::cast_possible_truncation, reason = "PROCESSENTRY32W is a fixed struct of a few hundred bytes")]
const ENTRY_SIZE: u32 = size_of::<PROCESSENTRY32W>() as u32;

/// The executable's file name, up to the first NUL of the fixed-size field.
fn exe_name(field: &[u16]) -> String {
    let end = field.iter().position(|c| *c == 0).unwrap_or(field.len());
    String::from_utf16_lossy(&field[..end])
}

/// Every running process. An empty list when the snapshot fails (logged by the caller).
#[expect(unsafe_code, reason = "the Toolhelp process snapshot has no safe wrapper in std or the windows crate")]
pub(crate) fn snapshot() -> anyhow::Result<Vec<ProcEntry>> {
    // SAFETY: TH32CS_SNAPPROCESS with process id 0 snapshots every process; the call takes no
    // pointer, and on success returns a handle this function owns and closes below.
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }?;
    let mut entry = PROCESSENTRY32W { dwSize: ENTRY_SIZE, ..Default::default() };
    let mut out = Vec::new();
    // SAFETY: `snap` is the live snapshot handle above, and `&mut entry` points to a writable
    // PROCESSENTRY32W owned by this frame, with `dwSize` set as the API requires.
    let mut more = unsafe { Process32FirstW(snap, &mut entry) }.is_ok();
    while more {
        out.push(ProcEntry { pid: entry.th32ProcessID, ppid: entry.th32ParentProcessID, exe: exe_name(&entry.szExeFile) });
        // SAFETY: as for `Process32FirstW`: same live handle, same writable entry.
        more = unsafe { Process32NextW(snap, &mut entry) }.is_ok();
    }
    // SAFETY: `snap` came from CreateToolhelp32Snapshot above, is not used after this line and
    // is closed exactly once.
    let _ = unsafe { CloseHandle(snap) };
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_process_is_in_the_snapshot() {
        let procs = snapshot().unwrap();
        let me = procs.iter().find(|p| p.pid == std::process::id()).expect("this test process");
        assert!(me.exe.to_ascii_lowercase().ends_with(".exe"), "{}", me.exe);
    }

    #[test]
    fn names_stop_at_the_first_nul() {
        let mut field = [0u16; 8];
        for (i, c) in "a.exe".encode_utf16().enumerate() {
            field[i] = c;
        }
        assert_eq!(exe_name(&field), "a.exe");
        assert_eq!(exe_name(&"abc".encode_utf16().collect::<Vec<_>>()), "abc");
    }
}
