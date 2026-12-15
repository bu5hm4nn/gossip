use std::{env, path::Path, process::Command};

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
    println!("cargo:rerun-if-env-changed=GOSSIP_RELEASE_FLAVOR");
    let build_commit = env::var("GOSSIP_BUILD_COMMIT").ok();
    let release_flavor = env::var("GOSSIP_RELEASE_FLAVOR")
        .ok()
        .filter(|flavor| !flavor.trim().is_empty());
    if build_commit.is_none() || release_flavor.is_none() {
        watch_git_path("HEAD");
    }
    let version_suffix = release_flavor
        .or_else(|| {
            git(&["symbolic-ref", "--quiet", "HEAD"])
                .and_then(|reference| reference.strip_prefix("refs/heads/").map(str::to_owned))
        })
        .unwrap_or_default();
    println!(
        "cargo:rustc-env=GOSSIP_VERSION_SUFFIX={}",
        version_suffix.trim()
    );

    let git_hash = build_commit.unwrap_or_else(|| {
        if let Some(reference) = git(&["symbolic-ref", "--quiet", "HEAD"]) {
            watch_git_path(&reference);
            watch_git_path("packed-refs");
        }
        git(&["rev-parse", "HEAD"]).unwrap_or_default()
    });
    println!("cargo:rustc-env=GIT_HASH={}", git_hash.trim());
}
