//! Starts Fermata in the tray when the person signs in to Windows, unless they turned it off.
//!
//! The choice is kept in the app's data, and each launch brings the registry in line with it. An
//! upgrade that uninstalls the old version first deletes the registry value.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::PathBuf;

use tauri::State;
use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
use windows_registry::CURRENT_USER;

/// The argument of a launch that shows no window.
pub const BACKGROUND: &str = "--background";
/// The uninstaller deletes the value named after `productName`.
const NAME: &str = "Fermata";
const WINDOWS: &str = r"Software\Microsoft\Windows\CurrentVersion";

pub struct Autostart {
    /// A file that exists while the person has it off.
    off: PathBuf,
    /// The key that holds `Run`. `None` in development, whose builds never start with Windows.
    key: Option<String>,
}

impl Autostart {
    #[cfg_attr(test, expect(dead_code, reason = "only the app calls it"))]
    pub fn new(off: PathBuf) -> Self {
        Self {
            off,
            key: (!cfg!(debug_assertions)).then(|| WINDOWS.to_owned()),
        }
    }

    fn on(&self) -> io::Result<bool> {
        Ok(!self.off.try_exists()? && !self.blocked()?)
    }

    fn set(&self, on: bool) -> io::Result<()> {
        if on {
            self.unblock()?;
        }
        self.register(on)?;
        if !on {
            return fs::write(&self.off, "");
        }
        match fs::remove_file(&self.off) {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }

    /// Registers this executable, wherever it is installed now, or nothing while it is off.
    pub fn refresh(&self) -> io::Result<()> {
        self.register(!self.off.try_exists()?)
    }

    fn register(&self, on: bool) -> io::Result<()> {
        let Some(key) = &self.key else {
            return Ok(());
        };
        let run = CURRENT_USER.create(format!(r"{key}\Run"))?;
        if on {
            let program = std::env::current_exe()?;
            run.set_string(NAME, format!("\"{}\" {BACKGROUND}", program.display()))?;
        } else {
            present(run.remove_value(NAME))?;
        }
        Ok(())
    }

    /// Whether the person turned it off in Windows, in Task Manager or the Settings app.
    fn blocked(&self) -> io::Result<bool> {
        let Some(key) = &self.key else {
            return Ok(false);
        };
        let state = CURRENT_USER
            .open(approvals(key))
            .and_then(|approvals| approvals.get_value(NAME));
        // Windows sets the lowest bit of the first byte.
        Ok(present(state)?.is_some_and(|state| state.first().is_some_and(|byte| byte & 1 == 1)))
    }

    fn unblock(&self) -> io::Result<()> {
        if let Some(key) = &self.key {
            present(CURRENT_USER.create(approvals(key))?.remove_value(NAME))?;
        }
        Ok(())
    }
}

fn approvals(key: &str) -> String {
    format!(r"{key}\Explorer\StartupApproved\Run")
}

/// `None` when the key or value does not exist.
fn present<T>(result: windows_registry::Result<T>) -> io::Result<Option<T>> {
    match result {
        Err(error) if error.code() == ERROR_FILE_NOT_FOUND.to_hresult() => Ok(None),
        result => Ok(Some(result?)),
    }
}

#[tauri::command(async)]
#[specta::specta]
pub fn autostart(autostart: State<'_, Autostart>) -> Result<bool, String> {
    autostart.on().map_err(|error| error.to_string())
}

#[tauri::command(async)]
#[specta::specta]
pub fn set_autostart(on: bool, autostart: State<'_, Autostart>) -> Result<(), String> {
    autostart.set(on).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use windows_registry::Type;

    use super::*;

    /// An install with a registry key of its own, never the one Windows starts programs from.
    struct Install {
        autostart: Autostart,
        key: String,
        _data: tempfile::TempDir,
    }

    impl Install {
        fn new(name: &str) -> Self {
            let data = tempfile::tempdir().unwrap();
            let key = format!(r"Software\FermataTest-{name}-{}", std::process::id());
            Self {
                autostart: Autostart {
                    off: data.path().join("autostart-off"),
                    key: Some(key.clone()),
                },
                key,
                _data: data,
            }
        }

        fn registered(&self) -> Option<String> {
            let run = CURRENT_USER.open(format!(r"{}\Run", self.key)).ok()?;
            run.get_string(NAME).ok()
        }

        /// What the uninstaller of an upgrade does.
        fn unregister(&self) {
            let run = CURRENT_USER.create(format!(r"{}\Run", self.key)).unwrap();
            run.remove_value(NAME).unwrap();
        }

        fn turn_off_in_windows(&self) {
            let approvals = CURRENT_USER.create(approvals(&self.key)).unwrap();
            let state = [3, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8];
            approvals.set_bytes(NAME, Type::Bytes, &state).unwrap();
        }
    }

    impl Drop for Install {
        fn drop(&mut self) {
            let _ = CURRENT_USER.remove_tree(&self.key);
        }
    }

    #[test]
    fn a_new_install_starts_with_windows_in_the_background() {
        let install = Install::new("new");
        install.autostart.refresh().unwrap();
        let program = std::env::current_exe().unwrap();
        assert_eq!(
            install.registered(),
            Some(format!("\"{}\" --background", program.display()))
        );
        assert!(install.autostart.on().unwrap());
    }

    #[test]
    fn the_choice_outlives_an_upgrade() {
        let install = Install::new("upgrade");
        install.autostart.refresh().unwrap();
        install.unregister();
        install.autostart.refresh().unwrap();
        assert!(install.registered().is_some());

        for _ in 0..2 {
            install.autostart.set(false).unwrap();
        }
        install.autostart.refresh().unwrap();
        assert_eq!(install.registered(), None);
        assert!(!install.autostart.on().unwrap());
    }

    #[test]
    fn turning_it_off_in_windows_holds_until_it_is_turned_on_here() {
        let install = Install::new("windows");
        install.autostart.refresh().unwrap();
        install.turn_off_in_windows();
        install.autostart.refresh().unwrap();
        assert!(!install.autostart.on().unwrap());

        install.autostart.set(true).unwrap();
        assert!(install.autostart.on().unwrap());
        assert!(install.registered().is_some());
    }
}
