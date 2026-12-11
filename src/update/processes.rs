//! Finds other running copies of Folio, so an update does not close a window that has unsaved
//! changes.

use crate::fsutil::same_path;
use std::path::{Path, PathBuf};
use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};

/// True when a process other than `own_pid` runs from the program file `exe`. A process that
/// Windows does not let this one look at (another account's) is not counted.
pub fn other_copies_running(exe: &Path, own_pid: u32) -> bool {
    let Some(name) = exe.file_name().map(|n| n.to_string_lossy().into_owned()) else {
        return false;
    };
    processes_named(&name)
        .into_iter()
        .filter(|&pid| pid != own_pid)
        .any(|pid| image_path(pid).is_some_and(|path| same_path(&path, exe)))
}

/// The ids of the running processes whose program file has `name` (ignoring case).
fn processes_named(name: &str) -> Vec<u32> {
    let mut found = Vec::new();
    // SAFETY: `entry` is zeroed with its size set, as the calls need; the snapshot is checked
    // and closed on every path; the file name is read only up to its NUL, inside the array.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return found;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snapshot, &raw mut entry) != 0;
        while more {
            let length = entry
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.szExeFile.len());
            if String::from_utf16_lossy(&entry.szExeFile[..length]).eq_ignore_ascii_case(name) {
                found.push(entry.th32ProcessID);
            }
            more = Process32NextW(snapshot, &raw mut entry) != 0;
        }
        CloseHandle(snapshot);
    }
    found
}

/// The full path of the program file of process `pid`, or `None` when it cannot be read.
fn image_path(pid: u32) -> Option<PathBuf> {
    let mut buffer = vec![0u16; 32 * 1024];
    let mut length = buffer.len() as u32;
    // SAFETY: the buffer holds `length` units and the call says how many it wrote; the process
    // handle is checked and closed on every path.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let ok = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, buffer.as_mut_ptr(), &raw mut length);
        CloseHandle(process);
        (ok != 0).then(|| PathBuf::from(String::from_utf16_lossy(&buffer[..length as usize])))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    /// Starts a copy of a system program named `folio.exe` in a new folder, which runs for a
    /// while. Returns the child and the path of the copy.
    fn fake_folio(folder: &str) -> (std::process::Child, PathBuf) {
        let dir = std::env::temp_dir().join(format!("folio-processes-test-{}-{folder}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("folio.exe");
        let system = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap();
        std::fs::copy(system.join("System32").join("ping.exe"), &exe).unwrap();
        let child = Command::new(&exe)
            .args(["-n", "60", "127.0.0.1"])
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        (child, exe)
    }

    #[test]
    fn finds_other_copies_by_their_program_file_and_not_this_one() {
        let (mut first, first_exe) = fake_folio("a");
        let (mut second, second_exe) = fake_folio("b");
        let own = std::process::id();
        // Another process runs from this file; it is not the same as the one in the other folder.
        assert!(other_copies_running(&first_exe, own));
        assert!(other_copies_running(&second_exe, own));
        // The only process from that file is this one: no other.
        assert!(!other_copies_running(&first_exe, first.id()));
        first.kill().unwrap();
        first.wait().unwrap();
        assert!(!other_copies_running(&first_exe, own), "it has ended");
        assert!(
            other_copies_running(&second_exe, own),
            "the other folder's copy still runs"
        );
        second.kill().unwrap();
        second.wait().unwrap();
        for exe in [first_exe, second_exe] {
            std::fs::remove_dir_all(exe.parent().unwrap()).unwrap();
        }
    }
}
