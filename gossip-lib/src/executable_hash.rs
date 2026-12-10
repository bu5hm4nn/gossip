//! SHA-512 identity of this process's on-disk executable, computed once at startup.

use sha2::{Digest, Sha512};
use std::fs::File;
use std::io::{self, Read};
use std::sync::{Once, OnceLock};
use std::thread;

static START: Once = Once::new();
static RESULT: OnceLock<io::Result<String>> = OnceLock::new();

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
    RESULT.get().map(|result| result.as_deref())
}

fn open_executable() -> io::Result<File> {
    // On Linux this opens the running executable even if an upgrade replaced its pathname.
    #[cfg(target_os = "linux")]
    let path = "/proc/self/exe";
    #[cfg(not(target_os = "linux"))]
    let path = std::env::current_exe()?;
    File::open(path)
}

fn hash_reader(mut reader: impl Read) -> io::Result<String> {
    let mut hasher = Sha512::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => return Ok(hex::encode(hasher.finalize())),
            Ok(n) => hasher.update(&buffer[..n]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha512_known_vector() {
        assert_eq!(
            hash_reader(&b"abc"[..]).unwrap(),
            concat!(
                "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a",
                "2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
            )
        );
    }
}
