use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=../../assets/flowpeer.ico");
    println!("cargo:rerun-if-changed=resources.rc");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let key = format!("CC_{}", env::var("TARGET").unwrap().replace('-', "_"));
    println!("cargo:rerun-if-env-changed={key}");
    let Some(compiler) = env::var_os(key).map(PathBuf::from) else {
        println!("cargo:warning=Use scripts/build-windows.ps1 to embed Windows resources");
        return;
    };
    let resource_compiler = compiler.parent().unwrap().join("llvm-windres.exe");
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::copy(root.join("../../assets/flowpeer.ico"), out.join("app.ico")).expect("copy icon");
    fs::copy(root.join("resources.rc"), out.join("resources.rc")).expect("copy resources");
    let status = Command::new(resource_compiler)
        .current_dir(&out)
        .args([
            "-i",
            "resources.rc",
            "-o",
            "resources.o",
            "-O",
            "coff",
            "--target=pe-x86-64",
        ])
        .status()
        .expect("start resource compiler");
    assert!(status.success(), "Windows resource compilation failed");
    println!(
        "cargo:rustc-link-arg-bin=flowpeer={}",
        out.join("resources.o").display()
    );
}
