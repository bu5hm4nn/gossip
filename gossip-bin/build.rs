use std::{path::Path, process::Command};

fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn watch_git_path(name: &str) {
    if let Some(path) = git(&["rev-parse", "--git-path", name]).filter(|p| Path::new(p).is_file()) {
        println!("cargo:rerun-if-changed={path}");
    }
}

fn main() {
    // link to bundled libraries
    #[cfg(target_os = "macos")]
    println!("cargo:rustc-link-arg=-Wl,-rpath,@loader_path");

    #[cfg(target_os = "linux")]
    println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=GOSSIP_BUILD_COMMIT");
    let git_hash = std::env::var("GOSSIP_BUILD_COMMIT").unwrap_or_else(|_| {
        watch_git_path("HEAD");
        if let Some(reference) = git(&["symbolic-ref", "--quiet", "HEAD"]) {
            watch_git_path(&reference);
            watch_git_path("packed-refs");
        }
        git(&["rev-parse", "HEAD"]).unwrap_or_default()
    });
    println!("cargo:rustc-env=GIT_HASH={}", git_hash.trim());
}
