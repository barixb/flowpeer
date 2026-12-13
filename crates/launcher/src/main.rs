#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]
mod bridge;
use std::path::{Path, PathBuf};

struct LaunchOptions {
    profile: Option<PathBuf>,
    source: Option<String>,
    initialize_language: bool,
}

fn parse_arguments(args: &[String]) -> Result<LaunchOptions, String> {
    let mut options = LaunchOptions {
        profile: None,
        source: None,
        initialize_language: false,
    };
    let mut arguments = args.iter();
    while let Some(argument) = arguments.next() {
        if argument == "--initialize-language" {
            options.initialize_language = true;
        } else if argument == "--profile" {
            if options.profile.is_some() {
                return Err("--profile specified twice".into());
            }
            options.profile = Some(PathBuf::from(
                arguments
                    .next()
                    .filter(|s| !s.is_empty())
                    .ok_or("--profile requires a directory")?,
            ));
        } else if argument.starts_with("magnet:")
            || Path::new(argument)
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("torrent"))
        {
            if options.source.replace(argument.clone()).is_some() {
                return Err("Open one torrent at a time".into());
            }
        } else {
            return Err(format!("Unrecognized argument: {argument}. Use --help."));
        }
    }
    Ok(options)
}

fn profile_path(executable: &Path, local_app_data: Option<PathBuf>) -> PathBuf {
    let parent = executable.parent().unwrap_or(Path::new("."));
    let portable = parent.join("flowpeer-profile");
    let legacy_portable = parent.join("BurstPeer-profile");
    if portable.is_dir() {
        return portable;
    }
    if legacy_portable.is_dir() {
        return legacy_portable;
    }
    if parent.join("portable.flag").is_file() {
        return portable;
    }
    if let Some(base) = local_app_data {
        let modern = base.join("flowpeer/profile");
        let legacy = base.join("BurstPeer/profile");
        if !modern.is_dir() && legacy.is_dir() {
            legacy
        } else {
            modern
        }
    } else {
        portable
    }
}

fn apply_installer_language(
    app: &mut burstpeer_application::Application,
    executable: &Path,
) -> Result<(), String> {
    let marker = executable
        .parent()
        .unwrap_or(Path::new("."))
        .join("setup-language.txt");
    let Ok(bytes) = std::fs::read(marker) else {
        return Ok(());
    };
    if bytes.len() > 256 {
        return Err("Invalid setup language marker".into());
    }
    let marker = std::str::from_utf8(&bytes)
        .map_err(|_| "Invalid setup language encoding")?
        .trim();
    let language = marker.split('|').next().unwrap_or("");
    if !matches!(language, "it" | "en") {
        return Err("Invalid setup language".into());
    }
    if app.settings.get("ui.setup_language_applied") != Some(marker) {
        app.set_settings(
            &[
                ("ui.language".into(), language.into()),
                ("ui.setup_language_applied".into(), marker.into()),
            ],
            None,
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args
        .iter()
        .any(|a| matches!(a.as_str(), "--help" | "-h" | "--version" | "--doctor"))
    {
        println!(
            "flowpeer {}\nUsage: flowpeer [--profile DIRECTORY] [FILE.torrent | MAGNET]\nOpened sources require destination confirmation.\nCLI: flowpeer-cli --help.",
            burstpeer_application::PRODUCT_VERSION
        );
        return;
    }
    let result = (|| {
        let options = parse_arguments(&args)?;
        let executable = std::env::current_exe().map_err(|e| e.to_string())?;
        let profile = options.profile.unwrap_or_else(|| {
            profile_path(
                &executable,
                std::env::var_os("LOCALAPPDATA").map(PathBuf::from),
            )
        });
        let opening = if options.initialize_language {
            burstpeer_application::Application::open_offline(&profile)
        } else {
            burstpeer_application::Application::open(&profile)
        };
        let mut application = opening.map_err(|error| {
            format!("{error}\n\nProfilo: {}\nChiudi eventuali altre finestre flowpeer che usano questo profilo. Controlla che la cartella sia accessibile e la porta configurata sia libera.", profile.display())
        })?;
        apply_installer_language(&mut application, &executable)?;
        if options.initialize_language {
            application.shutdown().map_err(|e| e.to_string())?;
            return Ok(());
        }
        burstpeer_desktop::run_with_source(bridge::Backend::new(application), options.source)
    })();
    if let Err(error) = result {
        eprintln!("flowpeer: {error}");
        burstpeer_desktop::show_startup_error(&error);
        std::process::exit(1);
    }
}

#[cfg(test)]
mod launch_tests {
    use super::*;
    #[test]
    fn installer_language_is_applied_once_per_install_and_preferences_remain_editable() {
        use std::{
            fs,
            time::{SystemTime, UNIX_EPOCH},
        };
        let root = std::env::temp_dir().join(format!(
            "burstpeer-language-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        let exe = root.join("flowpeer.exe");
        let profile = root.join("profile");
        let mut app = burstpeer_application::Application::open_offline(&profile).unwrap();
        fs::write(root.join("setup-language.txt"), "en|install-one").unwrap();
        apply_installer_language(&mut app, &exe).unwrap();
        assert_eq!(app.settings.get("ui.language"), Some("en"));
        app.set_setting("ui.language", "it", None).unwrap();
        apply_installer_language(&mut app, &exe).unwrap();
        assert_eq!(app.settings.get("ui.language"), Some("it"));
        fs::write(root.join("setup-language.txt"), "en|install-two").unwrap();
        apply_installer_language(&mut app, &exe).unwrap();
        assert_eq!(app.settings.get("ui.language"), Some("en"));
        fs::write(root.join("setup-language.txt"), "it|install-three").unwrap();
        apply_installer_language(&mut app, &exe).unwrap();
        assert_eq!(app.settings.get("ui.language"), Some("it"));
        app.shutdown().unwrap();
        drop(app);
        let app = burstpeer_application::Application::open_offline(&profile).unwrap();
        assert_eq!(app.settings.get("ui.language"), Some("it"));
        app.shutdown().unwrap();
        drop(app);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn shell_sources_are_reviewed_and_profile_argument_is_explicit() {
        let args = [
            "--profile",
            "test-profile",
            "C:\\Downloads\\example.torrent",
        ]
        .map(str::to_owned);
        let options = parse_arguments(&args).unwrap();
        assert_eq!(options.profile.unwrap(), PathBuf::from("test-profile"));
        assert_eq!(
            options.source.as_deref(),
            Some("C:\\Downloads\\example.torrent")
        );
        assert!(parse_arguments(&["--profile".into()]).is_err());
        assert!(parse_arguments(&["bad.exe".into()]).is_err());
        assert!(parse_arguments(&["a.torrent".into(), "b.torrent".into()]).is_err());
    }
    #[test]
    fn installed_profile_is_outside_program_directory() {
        let root = std::env::temp_dir().join(format!("burstpeer-layout-{}", std::process::id()));
        assert_eq!(
            profile_path(
                &root.join("Programs/flowpeer/flowpeer.exe"),
                Some(root.clone())
            ),
            root.join("flowpeer/profile")
        );
    }
    #[test]
    fn rebrand_reuses_legacy_profiles_and_prefers_an_existing_flowpeer_profile() {
        use std::{
            fs,
            time::{SystemTime, UNIX_EPOCH},
        };
        let root = std::env::temp_dir().join(format!(
            "flowpeer-profile-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let exe = root.join("Programs/flowpeer/flowpeer.exe");
        let parent = exe.parent().unwrap();
        fs::create_dir_all(parent).unwrap();
        let legacy = root.join("BurstPeer/profile");
        fs::create_dir_all(&legacy).unwrap();
        fs::write(legacy.join("keep.txt"), b"legacy settings").unwrap();
        assert_eq!(profile_path(&exe, Some(root.clone())), legacy);
        let modern = root.join("flowpeer/profile");
        fs::create_dir_all(&modern).unwrap();
        assert_eq!(profile_path(&exe, Some(root.clone())), modern);
        let old_portable = parent.join("BurstPeer-profile");
        fs::create_dir_all(&old_portable).unwrap();
        assert_eq!(profile_path(&exe, Some(root.clone())), old_portable);
        let portable = parent.join("flowpeer-profile");
        fs::create_dir_all(&portable).unwrap();
        assert_eq!(profile_path(&exe, Some(root.clone())), portable);
        assert_eq!(
            fs::read(legacy.join("keep.txt")).unwrap(),
            b"legacy settings"
        );
        fs::remove_dir_all(&root).unwrap();
    }
}
