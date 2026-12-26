use std::env;
use std::path::Path;

fn main() {
    println!("cargo:rerun-if-changed=windows/llg.manifest");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let manifest_dir = env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR is set");
        let manifest_path = Path::new(&manifest_dir).join("windows").join("llg.manifest");
        // Embed an explicit asInvoker manifest. Without it Throne's
        // CreateProcessWithTokenW/CreateProcessAsUser privilege-drop path can
        // reject llg.exe with ERROR_ELEVATION_REQUIRED (740) when starting
        // Extra Core profiles.
        println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg=/MANIFESTINPUT:{}",
            manifest_path.display()
        );
    }
}
