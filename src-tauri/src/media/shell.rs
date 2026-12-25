//! Opening files, folders, and web pages in the person's other programs, from any thread, and
//! handing files to them by drag and drop.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::{fs, io, thread};

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize, IDataObject,
};
use windows::Win32::System::Ole::{DROPEFFECT_COPY, IDropSource, OleInitialize, OleUninitialize};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    BHID_DataObject, ILCreateFromPathW, ILFree, SEE_MASK_NOASYNC,
    SHCreateShellItemArrayFromIDLists, SHDoDragDrop, SHELLEXECUTEINFOW, ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_SWAPBUTTON, SW_SHOWNORMAL};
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

/// Lets the pointer carry copies of `files` to other programs as the file manager does, until the
/// button that pressed it goes up. Does nothing once it is up. Runs on the main thread, which owns
/// `window` and has the apartment that drag and drop needs.
pub(crate) fn drag_files(window: HWND, files: &[PathBuf]) -> Result<(), String> {
    if !primary_down() {
        return Ok(());
    }
    // SAFETY: It only counts up the apartment that the main thread already has.
    unsafe { OleInitialize(None) }.map_err(|error| error.to_string())?;
    let dragged = data_of(files).and_then(|data| {
        // SAFETY: `window` is the app's own. Without a drop source of ours the shell makes one,
        // which ends the drag when the button goes up.
        unsafe { SHDoDragDrop(Some(window), &data, None::<&IDropSource>, DROPEFFECT_COPY) }
    });
    // SAFETY: It ends what the call above began, and the drag dropped every interface.
    unsafe { OleUninitialize() };
    dragged.map(|_| ()).map_err(|error| error.to_string())
}

/// What the file manager hands other programs of `files`.
fn data_of(files: &[PathBuf]) -> windows::core::Result<IDataObject> {
    let items = Items::of(files)?;
    // SAFETY: `items` holds each list until the data object has copied it.
    unsafe { SHCreateShellItemArrayFromIDLists(&items.0)?.BindToHandler(None, &BHID_DataObject) }
}

/// Whether the primary mouse button is down, which the person may have swapped to the right one.
fn primary_down() -> bool {
    // SAFETY: Both only read the state of the system.
    unsafe {
        let swapped = GetSystemMetrics(SM_SWAPBUTTON) != 0;
        GetAsyncKeyState(i32::from(if swapped { VK_RBUTTON } else { VK_LBUTTON }.0)) < 0
    }
}

/// The shell's names of files, each freed with the list.
struct Items(Vec<*const ITEMIDLIST>);

impl Items {
    fn of(files: &[PathBuf]) -> windows::core::Result<Self> {
        let mut items = Self(Vec::with_capacity(files.len()));
        for file in files {
            // SAFETY: The path outlives the call, which copies it.
            let item = unsafe { ILCreateFromPathW(&HSTRING::from(file.as_path())) };
            if item.is_null() {
                return Err(windows::core::Error::from_thread());
            }
            items.0.push(item.cast_const());
        }
        Ok(items)
    }
}

impl Drop for Items {
    fn drop(&mut self) {
        for &item in &self.0 {
            // SAFETY: Each came from `ILCreateFromPathW` and is freed once.
            unsafe { ILFree(Some(item)) };
        }
    }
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
    fn dragged_files_reach_other_programs_as_the_file_managers_list_of_them() {
        use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
        use windows::Win32::System::Ole::{CF_HDROP, ReleaseStgMedium};
        use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

        let dir = tempfile::tempdir().unwrap();
        let files = ["one.png", "two.png"].map(|name| dir.path().join(name));
        for file in &files {
            fs::write(file, b"png").unwrap();
        }
        let named = in_apartment(|| {
            let data = data_of(&files).map_err(|error| error.to_string())?;
            let format = FORMATETC {
                cfFormat: CF_HDROP.0,
                dwAspect: DVASPECT_CONTENT.0,
                lindex: -1,
                tymed: TYMED_HGLOBAL.0 as u32,
                ..Default::default()
            };
            // SAFETY: The format asks for memory, which is a list of files, freed after reading.
            unsafe {
                let mut medium = data.GetData(&format).map_err(|error| error.to_string())?;
                let list = HDROP(medium.u.hGlobal.0);
                let names = (0..DragQueryFileW(list, u32::MAX, None))
                    .map(|at| {
                        let mut name = vec![0; 1024];
                        let length = DragQueryFileW(list, at, Some(&mut name)) as usize;
                        String::from_utf16_lossy(&name[..length])
                    })
                    .collect::<Vec<_>>();
                ReleaseStgMedium(&mut medium);
                Ok(names)
            }
        })
        .unwrap();
        let named: Vec<_> = named.iter().map(PathBuf::from).collect();
        assert_eq!(named, files);
        let gone = dir.path().join("gone.png");
        assert!(in_apartment(|| data_of(&[gone]).map(|_| ()).map_err(|e| e.to_string())).is_err());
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
