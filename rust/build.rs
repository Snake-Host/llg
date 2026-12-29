use std::env;
use std::fs;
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

fn resource_compilers() -> Vec<PathBuf> {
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
    tools
}

fn compile_resource(rc_file: &Path, work_dir: &Path, out_dir: &Path, label: &str) -> Result<PathBuf, String> {
    let res_file = out_dir.join(format!("{label}.res"));
    let file_name = rc_file
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| format!("invalid resource file name: {}", rc_file.display()))?;
    let mut errors = Vec::new();
    for tool in resource_compilers() {
        let output = Command::new(&tool)
            .arg("/fo")
            .arg(&res_file)
            .arg(file_name)
            .current_dir(work_dir)
            .output();
        match output {
            Ok(output) if output.status.success() && res_file.is_file() => return Ok(res_file),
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
    Err(errors.join("; "))
}

fn compile_resource_or_warn(rc_file: &Path, work_dir: &Path, out_dir: &Path, label: &str) {
    match compile_resource(rc_file, work_dir, out_dir, label) {
        Ok(resource) => println!("cargo:rustc-link-arg={}", resource.display()),
        Err(errors) => println!(
            "cargo:warning=unable to compile Windows {label} resource: {errors}"
        ),
    }
}

fn version_numbers(version: &str) -> [u16; 4] {
    let core = version.split(['-', '+']).next().unwrap_or(version);
    let mut parts = core.split('.');
    let mut numbers = [0u16; 4];
    for slot in numbers.iter_mut().take(3) {
        *slot = parts.next().and_then(|part| part.parse().ok()).unwrap_or(0);
    }
    numbers
}

fn write_version_resource(out_dir: &Path, version: &str) -> PathBuf {
    let [major, minor, patch, build] = version_numbers(version);
    let rc_path = out_dir.join("llg-version.rc");
    let content = format!(
        r#"1 VERSIONINFO
FILEVERSION {major},{minor},{patch},{build}
PRODUCTVERSION {major},{minor},{patch},{build}
FILEFLAGSMASK 0x3fL
FILEFLAGS 0x0L
FILEOS 0x40004L
FILETYPE 0x1L
FILESUBTYPE 0x0L
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "LossLessGaming"
      VALUE "FileDescription", "LossLessGaming (LLG)"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "llg"
      VALUE "OriginalFilename", "llg-windows-x86_64.exe"
      VALUE "ProductName", "LossLessGaming"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
    );
    fs::write(&rc_path, content)
        .unwrap_or_else(|err| panic!("failed to write {}: {err}", rc_path.display()));
    rc_path
}

fn main() {
    println!("cargo:rerun-if-changed=windows/llg.manifest");
    println!("cargo:rerun-if-changed=windows/llg.rc");
    println!("cargo:rerun-if-changed=assets/llg-icon.ico");
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");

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
        compile_resource_or_warn(
            &manifest_dir.join("windows").join("llg.rc"),
            &manifest_dir.join("windows"),
            &out_dir,
            "icon",
        );
        let version = env::var("CARGO_PKG_VERSION").expect("CARGO_PKG_VERSION is set");
        let version_rc = write_version_resource(&out_dir, &version);
        let version_resource = compile_resource(&version_rc, &out_dir, &out_dir, "version")
            .unwrap_or_else(|errors| {
                panic!("failed to compile Windows version resource: {errors}")
            });
        println!("cargo:rustc-link-arg={}", version_resource.display());
    }
}
