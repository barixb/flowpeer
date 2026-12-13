//! Build helper for Rust GNU raw-dylib imports on hosts with the bundled LLVM
//! linker but without GNU as.exe. It translates dlltool's import-library request
//! to LLVM Lib; it does not alter any dependency source or exported symbol.
use std::{env,fs,path::PathBuf,process::{self,Command}};

fn main() {
    if let Err(error)=run(){eprintln!("BurstPeer LLVM import-library helper: {error}");process::exit(1);}
}

fn run()->Result<(),String>{
    let mut args=env::args_os().skip(1);
    let(mut definition,mut dll,mut output)=(None,None,None);
    let mut machine="x64";
    while let Some(arg)=args.next(){
        match arg.to_str().ok_or("non-Unicode dlltool option")? {
            "-d"=>definition=Some(PathBuf::from(args.next().ok_or("missing -d value")?)),
            "-D"=>dll=Some(args.next().ok_or("missing -D value")?.into_string().map_err(|_|"non-Unicode DLL name")?),
            "-l"=>output=Some(PathBuf::from(args.next().ok_or("missing -l value")?)),
            "-m"=>{let m=args.next().ok_or("missing -m value")?;machine=match m.to_str(){Some("i386:x86-64")=>"x64",Some("i386")=>"x86",_=>return Err("unsupported architecture".into())};},
            "-f"|"--temp-prefix"=>{let _=args.next().ok_or("missing option value")?;},
            "--64"|"--32"|"--no-leading-underscore"|"--kill-at"=>{},
            other=>return Err(format!("unsupported dlltool option {other}")),
        }
    }
    let definition=definition.ok_or("missing definition path")?;
    let dll=dll.ok_or("missing DLL name")?;
    if dll.is_empty()||dll.contains(['\n','\r','"','/','\\']){return Err("invalid DLL base name".into());}
    let output=output.ok_or("missing output path")?;
    let lld=env::var_os("BURSTPEER_RUST_LLD").ok_or("BURSTPEER_RUST_LLD must point to the Rust toolchain rust-lld.exe")?;
    let bytes=fs::read(&definition).map_err(|e|e.to_string())?;
    if bytes.len()>16*1024*1024{return Err("definition file exceeds 16 MiB".into());}
    let body=std::str::from_utf8(&bytes).map_err(|_|"definition is not UTF-8")?;
    let mut content=String::new();
    if !body.lines().any(|line|line.trim_start().to_ascii_uppercase().starts_with("LIBRARY ")) {
        content.push_str(&format!("LIBRARY \"{dll}\"\n"));
    }
    content.push_str(body);
    let temporary=output.with_extension(format!("burstpeer-{}.def",process::id()));
    fs::write(&temporary,content).map_err(|e|e.to_string())?;
    let mut command=Command::new(lld);
    command.arg("-flavor").arg("link").arg("/lib").arg(format!("/machine:{machine}"))
        .arg(format!("/def:{}",temporary.display())).arg(format!("/out:{}",output.display()));
    #[cfg(windows)] {use std::os::windows::process::CommandExt;command.creation_flags(0x08000000);}
    let result=command.status().map_err(|e|e.to_string());
    let _=fs::remove_file(&temporary);
    let status=result?;
    if !status.success(){return Err(format!("LLVM Lib exited with {status}"));}
    Ok(())
}
