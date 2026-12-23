//! Moves files of the person's own to the Windows Recycle Bin.

use std::path::Path;
use std::thread;

use windows::Win32::Foundation::E_ABORT;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance, CoInitializeEx,
    CoUninitialize,
};
use windows::Win32::UI::Shell::{
    FOF_NO_UI, FOFX_EARLYFAILURE, FOFX_RECYCLEONDELETE, FileOperation, IFileOperation,
    IFileOperationProgressSink, IFileOperationProgressSink_Impl, IShellItem,
    SHCreateItemFromParsingName, TSF_DELETE_RECYCLE_IF_POSSIBLE,
};
use windows::core::{HRESULT, HSTRING, PCWSTR, Ref, Result, implement};

/// Moves `file` to the Recycle Bin. Fails and leaves it where it is when the bin cannot take it,
/// as on most network drives, where Windows would delete it for good.
pub fn recycle(file: &Path) -> std::result::Result<(), String> {
    // The shell needs an apartment of its own, which a pooled thread may not have.
    thread::scope(|scope| scope.spawn(|| in_apartment(file)).join())
        .map_err(|_| "moving a file to the Recycle Bin panicked".to_owned())?
        .map_err(|error| error.to_string())
}

fn in_apartment(file: &Path) -> Result<()> {
    // SAFETY: The thread is new, so nothing else set its apartment, and `delete` drops every
    // interface before the apartment ends.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).ok()?;
        let deleted = delete(file);
        CoUninitialize();
        deleted
    }
}

/// # Safety
/// Needs a single-threaded apartment.
unsafe fn delete(file: &Path) -> Result<()> {
    // SAFETY: The caller's apartment holds, and every argument lives through its call.
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(file), None)?;
        let operation: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        operation.SetOperationFlags(FOF_NO_UI | FOFX_EARLYFAILURE | FOFX_RECYCLEONDELETE)?;
        let sink: IFileOperationProgressSink = OnlyRecycle.into();
        operation.DeleteItem(&item, &sink)?;
        operation.PerformOperations()?;
        if operation.GetAnyOperationsAborted()?.as_bool() {
            return Err(E_ABORT.into());
        }
    }
    Ok(())
}

/// Stops a deletion that would not go through the Recycle Bin.
#[implement(IFileOperationProgressSink)]
struct OnlyRecycle;

#[rustfmt::skip]
impl IFileOperationProgressSink_Impl for OnlyRecycle_Impl {
    fn PreDeleteItem(&self, flags: u32, _: Ref<IShellItem>) -> Result<()> {
        if flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0.cast_unsigned() == 0 {
            return Err(E_ABORT.into());
        }
        Ok(())
    }

    fn StartOperations(&self) -> Result<()> { Ok(()) }
    fn FinishOperations(&self, _: HRESULT) -> Result<()> { Ok(()) }
    fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
    fn PreMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
    fn PreCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
    fn PostDeleteItem(&self, _: u32, _: Ref<IShellItem>, _: HRESULT, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
    fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: &PCWSTR, _: u32, _: HRESULT, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
    fn UpdateProgress(&self, _: u32, _: u32) -> Result<()> { Ok(()) }
    fn ResetTimer(&self) -> Result<()> { Ok(()) }
    fn PauseTimer(&self) -> Result<()> { Ok(()) }
    fn ResumeTimer(&self) -> Result<()> { Ok(()) }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::windows::fs::OpenOptionsExt;
    use std::path::{Component, PathBuf};

    use super::*;

    /// Files in the Recycle Bin of `drive` that hold `contents`. Other people's bins do not open.
    fn recycled(drive: &Path, contents: &[u8]) -> Vec<PathBuf> {
        (fs::read_dir(drive.join("$Recycle.Bin")).unwrap().flatten())
            .filter_map(|bin| fs::read_dir(bin.path()).ok())
            .flat_map(|bin| bin.flatten())
            .filter(|entry| {
                entry.file_name().to_string_lossy().starts_with("$R")
                    && (entry.metadata()).is_ok_and(|about| about.len() == contents.len() as u64)
            })
            .map(|entry| entry.path())
            .filter(|path| fs::read(path).is_ok_and(|bytes| bytes == contents))
            .collect()
    }

    #[test]
    #[ignore = "uses the Recycle Bin of the person who runs it"]
    fn a_file_lands_in_the_recycle_bin_and_an_open_one_stays() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("한글 shot.png");
        let contents = format!("fermata test {}", dir.path().display()).into_bytes();
        fs::write(&file, &contents).unwrap();
        let Some(Component::Prefix(drive)) = file.components().next() else {
            panic!("{} names no drive", file.display());
        };
        let drive = PathBuf::from(format!("{}\\", drive.as_os_str().display()));

        // As a program holds it that lets nobody delete it.
        let held = (fs::File::options().read(true).share_mode(1).open(&file)).unwrap();
        assert!(recycle(&file).is_err());
        assert!(file.exists());
        drop(held);

        recycle(&file).unwrap();
        assert!(!file.exists());
        let found = recycled(&drive, &contents);
        assert_eq!(found.len(), 1);
        // Leaves the bin as it was: the file, and the `$I` beside it that names where it was.
        let name = found[0].file_name().unwrap().to_string_lossy();
        fs::remove_file(found[0].with_file_name(name.replacen("$R", "$I", 1))).unwrap();
        fs::remove_file(&found[0]).unwrap();
        assert!(recycle(&file).is_err());
    }
}
