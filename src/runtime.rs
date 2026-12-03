//! ABI check for the pinned native speech runtime.
const SHERPA_VERSION: &str = "1.13.8";

pub fn require_runtime() -> Result<(), String> {
    // Native API returns a process-lifetime, NUL-terminated version string.
    let ptr = unsafe { sherpa_onnx_sys::SherpaOnnxGetVersionStr() };
    if ptr.is_null() {
        return Err("Native sherpa runtime returned no version".into());
    }
    let actual = unsafe { std::ffi::CStr::from_ptr(ptr) }.to_string_lossy();
    if actual.trim_start_matches('v') != SHERPA_VERSION {
        return Err(format!(
            "Native sherpa ABI mismatch: loaded {actual}, expected {SHERPA_VERSION}. Rebuild with the matching runtime libraries."
        ));
    }
    Ok(())
}
