//! Native Rust desktop. Importing or testing this crate never opens a window.
//! The only window entry point is [`run`], called explicitly by the launcher.
#![deny(unsafe_code)]

#[cfg(feature = "native")]
mod map_background;
#[cfg(feature = "native")]
mod map_tiles;
#[cfg(feature = "native")]
#[allow(unsafe_code)] // Audited Win32 COM boundary; all other desktop code denies unsafe.
mod native_dialog;

pub mod model;
#[cfg(feature = "native")]
mod ui;
#[cfg(any(feature = "native", test))]
mod worker;

pub use model::*;

/// Application adapter: runs exclusively on the desktop worker, never on a frame.
pub trait DesktopBackend: Send + 'static {
    fn snapshot(&mut self) -> Result<DesktopSnapshot, String>;
    fn execute(&mut self, action: DesktopAction) -> Result<String, String>;
    fn preview(&mut self, _source: &str) -> Result<ImportPreview, String> {
        Err("Anteprima non disponibile".into())
    }
}

/// Opens the native desktop, only on an explicit application launch.
/// No self-test, help command, or crate test calls this function.
#[cfg(feature = "native")]
pub fn run(backend: impl DesktopBackend) -> Result<(), String> {
    ui::run(Box::new(backend), None)
}

/// A shell-opened source is reviewed in the import dialog before any transfer.
#[cfg(feature = "native")]
pub fn run_with_source(backend: impl DesktopBackend, source: Option<String>) -> Result<(), String> {
    ui::run(Box::new(backend), source)
}

#[cfg(feature = "native")]
pub fn show_startup_error(message: &str) {
    native_dialog::show_startup_error(message);
}

#[cfg(feature = "native")]
pub fn open_directory(path: &std::path::Path) -> Result<(), String> {
    native_dialog::open_directory(path)
}
