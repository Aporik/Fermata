//! Opening files, folders, and web pages in the person's other programs, from any thread.

use std::ffi::OsStr;
use std::path::Path;
use std::{fs, io, thread};

use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
};
use windows::Win32::UI::Shell::{SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR};

/// Opens the file `path` in its default app.
pub fn open_file(path: &Path) -> Result<(), String> {
    fs::metadata(path).map_err(|error| error.to_string())?;
    execute(path.as_os_str())
}

/// Opens the folder `path` in the file manager.
pub fn open_folder(path: &Path) -> Result<(), String> {
    in_apartment(|| {
        tauri_plugin_opener::open_path(path, None::<&str>).map_err(|error| error.to_string())
    })
}

/// Opens `address` in the browser.
pub fn open_address(address: &str) -> Result<(), String> {
    execute(address.as_ref())
}

/// Does what a double-click on `target` does. The opener plugin cannot ask the shell to finish
/// before it returns, which a thread without a message loop needs.
fn execute(target: &OsStr) -> Result<(), String> {
    let target = HSTRING::from(target);
    in_apartment(|| {
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOASYNC,
            lpFile: PCWSTR(target.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        // SAFETY: `info` has its size, and `target` outlives the call.
        unsafe { ShellExecuteExW(&raw mut info) }
            // The low half of the code is the Win32 error, which then reads as `std`'s errors do.
            .map_err(|error| io::Error::from_raw_os_error(error.code().0 & 0xffff).to_string())
    })
}

/// Runs `work` on a thread of its own in the single-threaded apartment that the Windows shell
/// needs, which a pooled thread may not have.
pub(crate) fn in_apartment<T: Send>(
    work: impl FnOnce() -> Result<T, String> + Send,
) -> Result<T, String> {
    let run = || {
        // SAFETY: The thread is new, so nothing else set its apartment.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }
            .ok()
            .map_err(|error| error.to_string())?;
        let done = work();
        // SAFETY: It ends what the call above began, and `work` dropped every interface.
        unsafe { CoUninitialize() };
        done
    };
    thread::scope(|scope| scope.spawn(run).join())
        .map_err(|_| "a call to the Windows shell panicked".to_owned())?
}

#[cfg(test)]
mod tests {
    use windows::Win32::System::Com::{APTTYPE_MAINSTA, APTTYPE_STA, CoGetApartmentType};

    use super::*;

    #[test]
    fn shell_calls_get_a_single_threaded_apartment_and_leave_the_caller_without_one() {
        // SAFETY: Both arguments outlive the call.
        let apartment = || unsafe {
            let (mut kind, mut qualifier) = Default::default();
            CoGetApartmentType(&raw mut kind, &raw mut qualifier)
                .map(|()| kind)
                .map_err(|error| error.to_string())
        };
        // The first single-threaded apartment of a process is its main one.
        assert!([APTTYPE_STA, APTTYPE_MAINSTA].contains(&in_apartment(apartment).unwrap()));
        assert!(apartment().is_err());
    }

    #[test]
    fn a_file_that_is_gone_reads_as_the_opener_plugin_reports_it() {
        let dir = tempfile::tempdir().unwrap();
        let gone = dir.path().join("gone.mkv");
        let reported = tauri_plugin_opener::open_path(&gone, None::<&str>).unwrap_err();
        assert_eq!(open_file(&gone), Err(reported.to_string()));
        assert_eq!(open_folder(&gone), Err(reported.to_string()));
    }
}
