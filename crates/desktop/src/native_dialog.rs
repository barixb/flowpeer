//! Windows dialogs run only after an explicit click, on their own COM STA thread.
//! No test invokes the OS picker. The desktop frame never blocks on a modal call.
use std::sync::mpsc::{self, Receiver};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Picker {
    Torrent,
    Folder,
    File,
}
pub(crate) type PickerReceiver = Receiver<Result<Option<String>, String>>;

pub(crate) fn show_startup_error(message: &str) {
    #[cfg(windows)]
    {
        use windows::{
            Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW},
            core::{PCWSTR, w},
        };
        let text: Vec<u16> = message
            .replace('\0', " ")
            .encode_utf16()
            .chain(Some(0))
            .collect();
        // SAFETY: the UTF-16 message is terminated and lives through this modal call.
        unsafe {
            MessageBoxW(
                None,
                PCWSTR(text.as_ptr()),
                w!("flowpeer - Impossibile avviare"),
                MB_OK | MB_ICONERROR,
            );
        }
    }
    #[cfg(not(windows))]
    eprintln!("flowpeer: {message}");
}

pub(crate) fn spawn(kind: Picker) -> Result<PickerReceiver, String> {
    let (sender, receiver) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("burstpeer-file-dialog".into())
        .spawn(move || {
            let _ = sender.send(select(kind));
        })
        .map_err(|e| format!("Cannot open file dialog worker: {e}"))?;
    Ok(receiver)
}

#[cfg(not(windows))]
fn select(_: Picker) -> Result<Option<String>, String> {
    Err("Native file selection is currently available on Windows".into())
}

#[cfg(windows)]
fn select(kind: Picker) -> Result<Option<String>, String> {
    use windows::{
        Win32::{
            Foundation::ERROR_CANCELLED,
            System::Com::{
                CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
                CoTaskMemFree, CoUninitialize,
            },
            UI::Shell::{
                Common::COMDLG_FILTERSPEC, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM,
                FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog,
                SIGDN_FILESYSPATH,
            },
        },
        core::w,
    };
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            // SAFETY: this guard exists only after successful CoInitializeEx on this thread.
            unsafe { CoUninitialize() }
        }
    }
    let operation = || -> windows::core::Result<Option<String>> {
        // SAFETY: all COM interfaces remain on this dedicated STA thread. Borrowed
        // static wide strings and filter storage outlive the synchronous dialog.
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
            let _apartment = Apartment;
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            let mut options = dialog.GetOptions()? | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST;
            if kind == Picker::Folder {
                options |= FOS_PICKFOLDERS;
                dialog.SetTitle(w!("Scegli la cartella di download"))?;
            } else {
                options |= FOS_FILEMUSTEXIST;
                dialog.SetTitle(if kind == Picker::Torrent {
                    w!("Seleziona un file torrent")
                } else {
                    w!("Seleziona un file")
                })?;
                dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                    pszName: if kind == Picker::Torrent {
                        w!("Torrent (*.torrent)")
                    } else {
                        w!("Tutti i file")
                    },
                    pszSpec: if kind == Picker::Torrent {
                        w!("*.torrent")
                    } else {
                        w!("*.*")
                    },
                }])?;
            }
            dialog.SetOptions(options)?;
            if let Err(error) = dialog.Show(None) {
                if error.code() == windows::core::HRESULT::from_win32(ERROR_CANCELLED.0) {
                    return Ok(None);
                }
                return Err(error);
            }
            let name = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let result = name.to_string();
            // SAFETY: GetDisplayName returns a COM task allocator-owned string.
            CoTaskMemFree(Some(name.0.cast()));
            Ok(Some(result?))
        }
    };
    operation().map_err(|e| format!("Windows file dialog: {e}"))
}

/// Open a validated directory through the shell, without a command interpreter.
pub(crate) fn open_directory(path: &std::path::Path) -> Result<(), String> {
    if !path.is_absolute() || !path.is_dir() {
        return Err("Cartella non disponibile / Folder unavailable".into());
    }
    #[cfg(windows)]
    {
        use windows::{
            Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
            core::{PCWSTR, w},
        };
        let path: Vec<u16> = path
            .as_os_str()
            .to_string_lossy()
            .encode_utf16()
            .chain(Some(0))
            .collect();
        // SAFETY: validated absolute directory, NUL-terminated strings live through the call.
        let result = unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                PCWSTR(path.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        if result.0 as isize <= 32 {
            return Err("Impossibile aprire la cartella / Cannot open folder".into());
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        Err("Apertura cartella disponibile su Windows".into())
    }
}

/// Read the monitor work area in egui screen points, including monitors with negative origins.
pub(crate) fn monitor_work_area(x: f32, y: f32, pixels_per_point: f32) -> Option<[f32; 4]> {
    #[cfg(windows)]
    {
        use windows::Win32::{
            Foundation::POINT,
            Graphics::Gdi::{
                GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
            },
        };
        if !x.is_finite()
            || !y.is_finite()
            || !pixels_per_point.is_finite()
            || pixels_per_point <= 0.0
        {
            return None;
        }
        let point = POINT {
            x: (x * pixels_per_point).round() as i32,
            y: (y * pixels_per_point).round() as i32,
        };
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: POINT is passed by value; MONITORINFO is initialized with its required size and remains valid during the query.
        unsafe {
            let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
            if !GetMonitorInfoW(monitor, &mut info).as_bool() {
                return None;
            }
        }
        let r = info.rcWork;
        Some([
            r.left as f32 / pixels_per_point,
            r.top as f32 / pixels_per_point,
            r.right as f32 / pixels_per_point,
            r.bottom as f32 / pixels_per_point,
        ])
    }
    #[cfg(not(windows))]
    {
        let _ = (x, y, pixels_per_point);
        None
    }
}
