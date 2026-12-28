use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn windows_sdk_rc() -> Option<PathBuf> {
    let kits_root = PathBuf::from(env::var("ProgramFiles(x86)").ok()?)
        .join("Windows Kits")
        .join("10")
        .join("bin");
    let mut versions: Vec<PathBuf> = std::fs::read_dir(kits_root)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .collect();
    versions.sort();
    versions.reverse();
    for version in versions {
        for arch in ["x64", "x86", "arm64"] {
            let candidate = version.join(arch).join("rc.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn compile_resource_icon(manifest_dir: &Path, out_dir: &Path) -> Option<PathBuf> {
    let windows_dir = manifest_dir.join("windows");
    let rc_file = windows_dir.join("llg.rc");
    let res_file = out_dir.join("llg.res");
    let mut tools: Vec<PathBuf> = Vec::new();
    if let Ok(rc) = env::var("RC") {
        if !rc.trim().is_empty() {
            tools.push(PathBuf::from(rc));
        }
    }
    for name in ["llvm-rc", "rc.exe", "rc"] {
        if let Ok(path) = which(name) {
            tools.push(path);
        }
    }
    if let Some(path) = windows_sdk_rc() {
        tools.push(path);
    }
    let mut errors = Vec::new();
    for tool in tools {
        let output = Command::new(&tool)
            .arg("/fo")
            .arg(&res_file)
            .arg(rc_file.file_name().expect("llg.rc has a file name"))
            .current_dir(&windows_dir)
            .output();
        match output {
            Ok(output) if output.status.success() && res_file.is_file() => return Some(res_file),
            Ok(output) => {
                let stderr = String::from_utf8_lossy(&output.stderr);
                let stdout = String::from_utf8_lossy(&output.stdout);
                let detail = format!("{} {}", stderr.trim(), stdout.trim());
                errors.push(format!(
                    "{}: {} {}",
                    tool.display(),
                    output.status,
                    detail.trim()
                ));
            }
            Err(err) => errors.push(format!("{}: {err}", tool.display())),
        }
    }
    println!(
        "cargo:warning=unable to compile Windows icon resource (icon will be omitted): {}",
        errors.join("; ")
    );
    None
}

fn which(name: &str) -> Result<PathBuf, ()> {
    let path = env::var_os("PATH").ok_or(())?;
    for dir in env::split_paths(&path) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    Err(())
}

fn main() {
    println!("cargo:rerun-if-changed=windows/llg.manifest");
    println!("cargo:rerun-if-changed=windows/llg.rc");
    println!("cargo:rerun-if-changed=assets/llg-icon.ico");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let manifest_dir = env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR is set");
        let manifest_dir = Path::new(&manifest_dir);
        let manifest_path = manifest_dir.join("windows").join("llg.manifest");
        // Embed an explicit asInvoker manifest alongside the console-allocation
        // policy and application icon.
        println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg=/MANIFESTINPUT:{}",
            manifest_path.display()
        );
        let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR is set"));
        if let Some(resource) = compile_resource_icon(manifest_dir, &out_dir) {
            println!("cargo:rustc-link-arg={}", resource.display());
        }
    }
}
