//! SHA-256 and SHA-512 identity of this process's on-disk executable, computed once at startup.

use sha2::{Digest, Sha256, Sha512};
use std::fs::File;
use std::io::{self, Read};
use std::sync::{Once, OnceLock};
use std::thread;

static START: Once = Once::new();
static RESULT: OnceLock<io::Result<ExecutableHashes>> = OnceLock::new();

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutableHashes {
    pub sha256: String,
    pub sha512: String,
}

/// Start hashing on a background thread. Call this at process entry, before runtime setup.
pub fn start() {
    START.call_once(|| {
        if let Err(error) = thread::Builder::new()
            .name("executable-hash".to_owned())
            .spawn(|| {
                let _ = RESULT.set(open_executable().and_then(hash_reader));
            })
        {
            let _ = RESULT.set(Err(error));
        }
    });
}

/// Return the cached lowercase hex digest or error, or `None` while hashing is pending.
/// This never waits for the worker or touches the filesystem.
pub fn result() -> Option<Result<&'static str, &'static io::Error>> {
    hashes().map(|result| result.map(|hashes| hashes.sha512.as_str()))
}

/// Return both cached hashes without blocking.
pub fn hashes() -> Option<Result<&'static ExecutableHashes, &'static io::Error>> {
    RESULT.get().map(|result| result.as_ref())
}

/// Wait for the startup worker. Only call this off the UI and async runtime threads.
pub(crate) fn wait_for_hashes() -> Result<&'static ExecutableHashes, &'static io::Error> {
    start();
    RESULT.wait().as_ref()
}

fn open_executable() -> io::Result<File> {
    // On Linux this opens the running executable even if an upgrade replaced its pathname.
    #[cfg(target_os = "linux")]
    let path = "/proc/self/exe";
    #[cfg(not(target_os = "linux"))]
    let path = std::env::current_exe()?;
    File::open(path)
}

fn hash_reader(mut reader: impl Read) -> io::Result<ExecutableHashes> {
    let mut sha256 = Sha256::new();
    let mut sha512 = Sha512::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => {
                return Ok(ExecutableHashes {
                    sha256: hex::encode(sha256.finalize()),
                    sha512: hex::encode(sha512.finalize()),
                });
            }
            Ok(n) => {
                sha256.update(&buffer[..n]);
                sha512.update(&buffer[..n]);
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn executable_hashes_known_vector() {
        let hashes = hash_reader(&b"abc"[..]).unwrap();
        assert_eq!(
            hashes.sha256,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hashes.sha512,
            concat!(
                "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a",
                "2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
            )
        );
    }
}
