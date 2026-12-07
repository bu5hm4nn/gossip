use std::path::Path;
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

const NPUB: &str = "npub180cvv07tjdrrgpa0j7j7tmnyl2yr6yr7l8j4s3evf6u64th6gkwsyjh6w6";
const HEX: &str = "3bf0c63fcb93463407af97a5e5ee64fa883d107ef9e558472c4eb9aaaefa459d";

fn gossip(data: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_gossip"))
        .args(args)
        .env("GOSSIP_DIR", data)
        .env("GOSSIP_PROFILE", "import-public-key-test")
        .output()
        .expect("launch Gossip CLI")
}

#[test]
fn imports_only_public_keys_and_persists_them_across_processes() {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let base = std::env::temp_dir().join(format!("gossip-import-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&base).unwrap();
    struct Cleanup<'a>(&'a Path);
    impl Drop for Cleanup<'_> {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(self.0);
        }
    }
    let _cleanup = Cleanup(&base);

    for (directory, key) in [("npub", NPUB), ("hex", HEX)] {
        let data = base.join(directory);
        std::fs::create_dir(&data).unwrap();
        assert!(!gossip(&data, &["import_public_key"]).status.success());
        assert!(!gossip(&data, &["import_public_key", "not-a-key"])
            .status
            .success());
        let empty = gossip(&data, &["keys"]);
        assert!(empty.status.success());
        assert!(String::from_utf8_lossy(&empty.stdout).contains("No public key"));

        let imported = gossip(&data, &["import_public_key", key]);
        assert!(imported.status.success(), "{:?}", imported);
        let keys = gossip(&data, &["keys"]);
        assert!(keys.status.success(), "{:?}", keys);
        let keys = String::from_utf8_lossy(&keys.stdout);
        assert!(keys
            .lines()
            .any(|line| line == format!("public key: {NPUB}")));
        assert!(keys.lines().any(|line| line == "No encrypted private key"));
    }
}
