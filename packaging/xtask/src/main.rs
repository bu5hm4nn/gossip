use std::{
    env,
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

type Result<T> = std::result::Result<T, String>;
const USAGE: &str = "cargo package-release [--target <os>-<arch>] [--pkg deb|dmg|msi]\n                      [--out DIR] [--check] [--compare CANDIDATE_DIR]\n\nTargets: linux-x86_64, macos-arm64, macos-x86_64, windows-arm64, windows-x86_64.\nDefaults to the architecture and OS running Cargo. --check only checks prerequisites.\n--compare checks the unsigned installer against an extracted release-candidates artifact.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Target {
    os: &'static str,
    arch: &'static str,
    pkg: &'static str,
}

impl Target {
    fn parse(value: &str) -> Result<Self> {
        let (os, arch, pkg) = match value {
            "linux-x86_64" => ("linux", "x86_64", "deb"),
            "macos-arm64" => ("macos", "arm64", "dmg"),
            "macos-x86_64" => ("macos", "x86_64", "dmg"),
            "windows-arm64" => ("windows", "arm64", "msi"),
            "windows-x86_64" => ("windows", "x86_64", "msi"),
            _ => return Err(format!("Unsupported release target: {value}. See --help.")),
        };
        Ok(Self { os, arch, pkg })
    }

    fn name(self) -> String {
        format!("{}-{}", self.os, self.arch)
    }

    fn check_host(self, os: &str, arch: &str) -> Result<()> {
        match (self.os, os, arch) {
            ("linux", "linux", "x86_64") | ("macos", "macos", "aarch64") => Ok(()),
            ("windows", "windows", "aarch64") if self.arch == "arm64" => Ok(()),
            ("windows", "windows", "x86_64") if self.arch == "x86_64" => Ok(()),
            ("windows", _, _) => Err(format!("Run this release build on native Windows {} with matching Cargo and PowerShell. Cross-host or emulated tools do not match the release recipe.", self.arch)),
            ("macos", _, _) => Err("Both release DMGs are built with native ARM64 tools. Run this command on Apple Silicon macOS with native Cargo, not Intel or Rosetta.".into()),
            _ => Err("The release .deb requires an amd64 Linux host or guest with Docker; the release recipe does not use container CPU emulation.".into()),
        }
    }

    fn recipe(self, root: &Path, out: &Path, check: bool) -> Command {
        if self.os == "windows" {
            let mut cmd = Command::new("pwsh");
            cmd.args([
                "-NoProfile",
                "-NonInteractive",
                "-File",
                "packaging/windows/build_msi.ps1",
                "-Architecture",
            ])
            .arg(if self.arch == "arm64" { "arm64" } else { "x64" })
            .arg("-OutputDirectory")
            .arg(out);
            if check {
                cmd.arg("-CheckOnly");
            }
            cmd.current_dir(root);
            return cmd;
        }
        let mut cmd = Command::new("bash");
        if self.os == "macos" {
            cmd.arg("packaging/macos/build_macos.sh");
            if check {
                cmd.arg("--check");
            }
            cmd.arg(out)
                .arg(self.arch)
                .env_remove("GOSSIP_ALLOW_UNPINNED_XCODE");
        } else {
            cmd.arg("packaging/debian/deb.sh");
            if check {
                cmd.arg("--check");
            } else {
                cmd.arg(out);
            }
        }
        cmd.current_dir(root);
        cmd
    }
}

fn output(cmd: &mut Command, hint: &str) -> Result<String> {
    let out = cmd.output().map_err(|err| format!("{hint} ({err})"))?;
    if !out.status.success() {
        return Err(format!(
            "{hint}\n{}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    String::from_utf8(out.stdout).map_err(|err| format!("Invalid command output: {err}"))
}

fn run(cmd: &mut Command, hint: &str) -> Result<()> {
    let status = cmd.status().map_err(|err| {
        format!(
            "Could not run {}: {err}. Put it on PATH.",
            cmd.get_program().to_string_lossy()
        )
    })?;
    if status.success() {
        Ok(())
    } else {
        Err(hint.into())
    }
}

fn checksum(target: Target, path: &Path) -> Result<String> {
    let mut cmd = match target.os {
        "windows" => {
            let mut cmd = Command::new("pwsh");
            cmd.args(["-NoProfile", "-NonInteractive", "-Command", "$ErrorActionPreference='Stop'; (Get-FileHash -Algorithm SHA512 -LiteralPath $env:GOSSIP_HASH_FILE).Hash"])
                .env("GOSSIP_HASH_FILE", path);
            cmd
        }
        "macos" => {
            let mut cmd = Command::new("shasum");
            cmd.args(["-a", "512", "--"]).arg(path);
            cmd
        }
        _ => {
            let mut cmd = Command::new("sha512sum");
            cmd.arg("--").arg(path);
            cmd
        }
    };
    let text = output(&mut cmd, "Could not hash installer.")?;
    let hash = text.split_whitespace().next().unwrap_or_default();
    if hash.len() == 128 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(hash.to_ascii_lowercase())
    } else {
        Err("Expected a SHA-512 digest from the checksum tool.".into())
    }
}

fn one_installer(dir: &Path, pkg: &str) -> Result<PathBuf> {
    let mut files = fs::read_dir(dir)
        .map_err(|err| err.to_string())?
        .filter_map(|entry| match entry {
            Ok(entry) if entry.path().extension() == Some(OsStr::new(pkg)) => {
                Some(Ok(entry.path()))
            }
            Err(err) => Some(Err(err.to_string())),
            _ => None,
        });
    match (files.next(), files.next()) {
        (Some(Ok(path)), None) if path.is_file() => Ok(path),
        _ => Err(format!(
            "Expected exactly one .{pkg} installer in {}.",
            dir.display()
        )),
    }
}

fn verify_source(dir: &Path, commit: &str) -> Result<()> {
    let receipt = dir.join("release-source.txt");
    let text =
        fs::read_to_string(&receipt).map_err(|err| format!("{}: {err}", receipt.display()))?;
    let sources: Vec<_> = text
        .lines()
        .filter_map(|line| line.strip_prefix("source="))
        .collect();
    if sources == [commit] {
        Ok(())
    } else {
        Err("Candidate source does not match the checked-out commit.".into())
    }
}

fn execute() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let mut target = None;
    let mut pkg = None;
    let mut out = None;
    let mut candidate = None;
    let mut check = false;
    while let Some(arg) = args.next() {
        let mut value = || {
            args.next()
                .ok_or_else(|| format!("Missing value for {}.", arg.to_string_lossy()))
        };
        match arg.to_str() {
            Some("-h" | "--help") => {
                println!("{USAGE}");
                return Ok(());
            }
            Some("--target") => target = Some(value()?),
            Some("--pkg") => pkg = Some(value()?),
            Some("--out") => out = Some(PathBuf::from(value()?)),
            Some("--compare") => candidate = Some(PathBuf::from(value()?)),
            Some("--check") => check = true,
            _ => {
                return Err(format!(
                    "Unknown argument: {}. See --help.",
                    arg.to_string_lossy()
                ))
            }
        }
    }
    let arch = if env::consts::ARCH == "aarch64" {
        "arm64"
    } else {
        env::consts::ARCH
    };
    let native = format!("{}-{arch}", env::consts::OS);
    let target = Target::parse(
        target
            .as_deref()
            .map_or(Ok(native.as_str()), |t| t.to_str().ok_or("Invalid target."))?,
    )?;
    if pkg.as_deref().is_some_and(|p| p != OsStr::new(target.pkg)) {
        return Err(format!(
            "{} currently supports only --pkg {}.",
            target.name(),
            target.pkg
        ));
    }
    if check && candidate.is_some() {
        return Err("--check cannot be combined with --compare.".into());
    }
    target.check_host(env::consts::OS, env::consts::ARCH)?;
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .ok_or("Could not locate the checkout.")?;
    let cwd = env::current_dir().map_err(|err| err.to_string())?;
    let out = cwd.join(out.unwrap_or_else(|| {
        root.join("dist")
            .join(format!("{}-{}", target.pkg, target.name()))
    }));
    println!(
        "Checking {} prerequisites for {}...",
        target.pkg,
        target.name()
    );
    run(
        &mut target.recipe(root, &out, true),
        "Preflight failed. See the requirements above and docs/REPRODUCIBLE_RELEASES.md.",
    )?;
    if check {
        println!(
            "Prerequisites passed for {} ({}).",
            target.name(),
            target.pkg
        );
        return Ok(());
    }

    let git = |args: &[&str]| {
        output(
            Command::new("git").current_dir(root).args(args),
            "Use a Git checkout of the release source.",
        )
    };
    if !git(&["status", "--porcelain", "--untracked-files=no"])?.is_empty() {
        return Err(
            "Tracked files have local changes. Build from a clean checkout of the release tag."
                .into(),
        );
    }
    let commit = git(&["rev-parse", "HEAD"])?;
    let commit = commit.trim();
    let epoch = git(&["show", "-s", "--format=%ct", "HEAD"])?;
    if let Some(dir) = &candidate {
        verify_source(dir, commit)?;
    }
    fs::create_dir_all(&out).map_err(|err| format!("{}: {err}", out.display()))?;
    if fs::read_dir(&out)
        .map_err(|err| err.to_string())?
        .next()
        .is_some()
    {
        return Err(format!(
            "Output directory is not empty: {}. Choose a fresh --out directory.",
            out.display()
        ));
    }
    println!("Building {} from {commit}...", target.name());
    run(
        target
            .recipe(root, &out, false)
            .env("GOSSIP_BUILD_COMMIT", commit)
            .env("SOURCE_DATE_EPOCH", epoch.trim()),
        "Packaging failed.",
    )?;
    let installer = one_installer(&out, target.pkg)?;
    let inputs = out.join("build-inputs.txt");
    let mut receipt = format!(
        "source={commit}\nsource-date-epoch={}\nfeatures=lang-cjk\n",
        epoch.trim()
    );
    match fs::read_to_string(&inputs) {
        Ok(native_inputs) => receipt.push_str(&native_inputs),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(format!("{}: {err}", inputs.display())),
    }
    fs::write(&inputs, receipt).map_err(|err| format!("{}: {err}", inputs.display()))?;
    let name = installer
        .file_name()
        .unwrap()
        .to_str()
        .ok_or("Invalid installer filename.")?;
    let digest = checksum(target, &installer)?;
    let manifest = format!("{digest}  {name}\n");
    fs::write(out.join("SHA512SUMS.txt"), &manifest).map_err(|err| err.to_string())?;
    if target.pkg == "deb" {
        fs::write(out.join("payload.sha512"), &manifest).map_err(|err| err.to_string())?;
    }
    println!(
        "\nSource: {commit}\nOutput: {}\nSHA-512:\n{manifest}",
        out.display()
    );
    if let Some(dir) = candidate {
        if checksum(target, &dir.join(name))? != digest {
            return Err("Candidate installer differs; do not attest.".into());
        }
        println!("The complete unsigned installer matches the candidate.");
    }
    Ok(())
}

fn main() {
    if let Err(err) = execute() {
        eprintln!("package-release: {err}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_a_package_and_requires_the_release_build_host() {
        let win = Target::parse("windows-x86_64").unwrap();
        assert_eq!(win.pkg, "msi");
        assert!(win.check_host("windows", "x86_64").is_ok());
        assert!(win.check_host("windows", "aarch64").is_err());
        let arm = Target::parse("windows-arm64").unwrap();
        assert!(arm.check_host("windows", "aarch64").is_ok());
        assert!(arm.check_host("windows", "x86_64").is_err());
        let mac = Target::parse("macos-x86_64").unwrap();
        assert_eq!(mac.pkg, "dmg");
        assert!(mac.check_host("macos", "aarch64").is_ok());
        assert!(mac.check_host("macos", "x86_64").is_err());
        let linux = Target::parse("linux-x86_64").unwrap();
        assert_eq!(linux.pkg, "deb");
        assert!(linux.check_host("linux", "x86_64").is_ok());
        assert!(linux.check_host("linux", "aarch64").is_err());
        assert!(Target::parse("linux-arm64").is_err());
    }
}
