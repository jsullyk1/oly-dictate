use sha2::{Digest, Sha256};
use std::{io::Read, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=assets/runtime/sherpa-1.13.8.json");
    println!("cargo:rerun-if-env-changed=SHERPA_ONNX_ARCHIVE_DIR");
    println!("cargo:rerun-if-env-changed=SHERPA_ONNX_LIB_DIR");
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap();
    // Official bindings copy runtime libraries next to binaries/tests/examples.
    match os.as_str() {
        "linux" => println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN"),
        "macos" => println!("cargo:rustc-link-arg=-Wl,-rpath,@executable_path"),
        _ => {}
    }
    if std::env::var_os("SHERPA_ONNX_LIB_DIR").is_some() {
        println!(
            "cargo:warning=Using explicitly supplied native library directory; archive provenance is the caller's responsibility"
        );
        return;
    }
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap();
    let catalog: serde_json::Value =
        serde_json::from_str(include_str!("assets/runtime/sherpa-1.13.8.json")).unwrap();
    let entry = &catalog["archives"][format!("{os}-{arch}")];
    let name = entry["name"]
        .as_str()
        .expect("No pinned runtime archive for target; use a verified SHERPA_ONNX_LIB_DIR");
    let directory = std::env::var_os("SHERPA_ONNX_ARCHIVE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("native/archives"));
    let path = directory.join(name);
    println!("cargo:rerun-if-changed={}", path.display());
    let mut file = std::fs::File::open(&path).unwrap_or_else(|_| panic!(
        "Native runtime archive missing: {}. Run bash scripts/setup-native-runtime.sh before Cargo.", path.display()));
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 65_536];
    loop {
        let count = file.read(&mut buffer).expect("Read native runtime archive");
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    assert_eq!(
        format!("{:x}", hash.finalize()),
        entry["sha256"].as_str().unwrap(),
        "Native runtime archive checksum mismatch; rerun setup-native-runtime.sh"
    );
}
