#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    egui_youtube::run_native_e2e()
}

#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
fn main() {
    eprintln!("The native E2E test requires Apple Silicon macOS.");
    std::process::exit(77);
}
