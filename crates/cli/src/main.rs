use burstpeer_application::Application;
use burstpeer_contracts::{Command, CommandOrigin, TorrentId};
use std::{
    io::Read,
    path::{Path, PathBuf},
};
const HELP: &str = "STATUS: V1 development engine; final feature scope and qualification remain pending.\n\nUsage: flowpeer-cli [--profile DIRECTORY] [--isolated] COMMAND [ARGUMENTS]\n\n  doctor                     Show honest build/backend status without opening a GUI\n  inspect FILE.torrent       Validate V1/V2/hybrid metadata and print hashes\n  list                       Print durable catalog as JSON\n  add FILE.torrent           Import metadata, stopped; start explicitly\n  magnet URI                 Record a magnet; Start resolves V1 metadata\n  start TORRENT_ID           Save running intent; GUI or run keeps transfer alive\n  stop TORRENT_ID            Stop transfer and save stopped intent\n  recheck TORRENT_ID         Verify existing payload with V1 engine\n  remove TORRENT_ID          Remove from catalog; NEVER delete payload\n  run SECONDS                Run saved active torrents headlessly (1..86400s)\n  add-peer ID IP:PORT        Save a manual peer for a V1 torrent\n  settings                   Print requested/applied configuration status\n  set KEY VALUE              Validate and persist a manual requested setting\n  save-profile NAME          Save the current requested settings\n  use-profile NAME           Activate saved requested settings\n  profiles                   List local named profiles\n  backup DESTINATION         Write a verified new archive snapshot\n  serve IP:PORT TOKEN_FILE   Explicitly enable authenticated loopback API\n  help | --help              Print this help without opening profile or GUI\n\n--isolated disables tracker/DHT/LSD and binds loopback for local tests.\nDefault profile: ./flowpeer-profile (existing BurstPeer-profile is reused). No qBittorrent settings are imported.\n";
fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
fn run() -> Result<(), String> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let modern = PathBuf::from("flowpeer-profile");
    let legacy = PathBuf::from("BurstPeer-profile");
    let mut profile = if !modern.is_dir() && legacy.is_dir() {
        legacy
    } else {
        modern
    };
    let mut isolated = false;
    loop {
        match args.first().map(String::as_str) {
            Some("--isolated") => {
                args.remove(0);
                isolated = true;
            }
            Some("--profile") if args.len() > 2 && !args[1].starts_with("--") => {
                profile = PathBuf::from(args.remove(1));
                args.remove(0);
            }
            Some("--profile") => return Err("--profile requires a directory and command".into()),
            _ => break,
        }
    }
    let command = args.first().map(String::as_str).unwrap_or("help");
    if matches!(command, "help" | "--help" | "-h") {
        println!(
            "flowpeer {} — Rust desktop/core\n",
            burstpeer_application::PRODUCT_VERSION
        );
        print!("{HELP}");
        return Ok(());
    }
    if command == "--version" {
        println!("flowpeer {}", burstpeer_application::PRODUCT_VERSION);
        return Ok(());
    }
    if command == "doctor" {
        println!(
            "Build: {}\nApplication and metadata primitives: Rust\nTransfer backend: librqbit 9.1.0, first V1 integration\nNetwork: see docs/PREREQUISITES_2026-12-08.md for measured localhost results\nGUI: not opened by doctor\nRelease ready: NO\nRequired release functions still pending: V2/hybrid transfers, complete discovery qualification, I2P, SSL torrents, embedded tracker, full integration and interoperability\n",
            burstpeer_application::PRODUCT_VERSION
        );
        return Ok(());
    }
    if command == "inspect" {
        require_len(&args, 2)?;
        let mut bytes = Vec::new();
        std::fs::File::open(&args[1])
            .map_err(|_| "Cannot open input torrent")?
            .take(32 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "Cannot read input torrent")?;
        let m = burstpeer_protocol_v2::parse_torrent(&bytes).map_err(|e| e.to_string())?;
        println!(
            "Name: {}\nFormat: {:?}\nPayload bytes: {}\nFiles: {}\nPiece length: {}\nPrivate: {}",
            m.name,
            m.format,
            m.total_length,
            m.files.len(),
            m.piece_length,
            m.private
        );
        if let Some(h) = m.info_hash_v1 {
            println!("v1: {}", hex(&h));
        }
        if let Some(h) = m.info_hash_v2 {
            println!("v2: {}", hex(&h));
        }
        return Ok(());
    }
    let mut app = Application::open_for_command(
        profile,
        isolated.then(burstpeer_engine::LiveOptions::isolated),
        matches!(command, "run" | "serve"),
    )
    .map_err(|e| e.to_string())?;
    let result = match command {
        "list" => {
            println!("{}", burstpeer_api::session_json(&app)?);
            Ok(())
        }
        "add" => {
            require_len(&args, 2)?;
            let op = app
                .add_file(Path::new(&args[1]), None)
                .map_err(|e| e.to_string())?;
            println!(
                "Imported stopped: {}",
                op.torrent_id.map(|id| id.to_string()).unwrap_or_default()
            );
            Ok(())
        }
        "magnet" => {
            require_len(&args, 2)?;
            let op = app.add_magnet(&args[1], None).map_err(|e| e.to_string())?;
            println!(
                "Recorded magnet: {} (stopped; Start requests V1 metadata retrieval)",
                op.torrent_id.map(|id| id.to_string()).unwrap_or_default()
            );
            Ok(())
        }
        "run" => {
            require_len(&args, 2)?;
            let seconds: u64 = args[1]
                .parse()
                .map_err(|_| "Expected duration in seconds")?;
            if seconds == 0 || seconds > 86400 {
                return Err("Duration must be 1..=86400 seconds".into());
            }
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(seconds);
            while std::time::Instant::now() < deadline {
                println!("{}", burstpeer_api::session_json(&app)?);
                let _ = app.engine.poll_events(256);
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
            Ok(())
        }
        "add-peer" => {
            require_len(&args, 3)?;
            let torrent_id = TorrentId(
                u128::from_str_radix(&args[1], 16).map_err(|_| "Torrent ID must be hexadecimal")?,
            );
            let endpoint = args[2].parse().map_err(|_| "Expected explicit IP:port")?;
            app.execute(
                Command::AddPeer {
                    torrent_id,
                    endpoint: burstpeer_contracts::PeerEndpoint::Ip(endpoint),
                },
                CommandOrigin::Cli,
            )
            .map_err(|e| e.to_string())?;
            println!("Manual peer saved.");
            Ok(())
        }
        "start" | "stop" | "recheck" | "remove" => {
            require_len(&args, 2)?;
            let torrent_id = TorrentId(
                u128::from_str_radix(&args[1], 16).map_err(|_| "Torrent ID must be hexadecimal")?,
            );
            let request = match command {
                "start" => Command::Start { torrent_id },
                "stop" => Command::Stop { torrent_id },
                "recheck" => Command::Recheck { torrent_id },
                _ => Command::Remove {
                    torrent_id,
                    delete_data: false,
                },
            };
            let op = app
                .execute(request, CommandOrigin::Cli)
                .map_err(|e| e.to_string())?;
            println!("Operation {}: {:?}", op.id, op.state);
            Ok(())
        }
        "settings" => {
            println!("{}", burstpeer_api::settings_json(&app));
            Ok(())
        }
        "set" => {
            require_len(&args, 3)?;
            app.set_setting(&args[1], &args[2], None)
                .map_err(|e| e.to_string())?;
            println!("Setting saved. See settings for the effective V1 controls.");
            Ok(())
        }
        "save-profile" => {
            require_len(&args, 2)?;
            app.save_profile(&args[1]).map_err(|e| e.to_string())?;
            println!("Profile saved.");
            Ok(())
        }
        "use-profile" => {
            require_len(&args, 2)?;
            app.activate_profile(&args[1]).map_err(|e| e.to_string())?;
            println!("Profile activated; supported V1 rate settings applied.");
            Ok(())
        }
        "profiles" => {
            for name in app.profiles().map_err(|e| e.to_string())? {
                println!("{name}");
            }
            Ok(())
        }
        "backup" => {
            require_len(&args, 2)?;
            app.backup(Path::new(&args[1])).map_err(|e| e.to_string())?;
            println!("Verified backup written.");
            Ok(())
        }
        "serve" => {
            require_len(&args, 3)?;
            let address = args[1]
                .parse()
                .map_err(|_| "Expected an explicit IP:port")?;
            let mut token = String::new();
            std::fs::File::open(&args[2])
                .map_err(|_| "Cannot open token file")?
                .take(513)
                .read_to_string(&mut token)
                .map_err(|_| "Cannot read token file")?;
            return burstpeer_api::serve(app, address, token.trim_end_matches(['\r', '\n']).into());
        }
        _ => Err(format!("Unknown command: {command}; run --help")),
    };
    let shutdown = app.shutdown().map_err(|e| e.to_string());
    result.and(shutdown)
}
fn require_len(args: &[String], expected: usize) -> Result<(), String> {
    if args.len() != expected {
        Err("Invalid argument count; run --help".into())
    } else {
        Ok(())
    }
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
