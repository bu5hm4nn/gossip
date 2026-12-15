use gossip_lib::proof_of_work::{
    committed_work, MiningOptions, MiningPriority, ATTESTATION_MIN_BITS,
};
use gossip_lib::UserIdentity;
use nostr_types::{Event, EventKind, Identity, PreEvent, Tag, Unixtime};
use std::num::NonZeroUsize;
use std::time::Instant;

fn fixture() -> (UserIdentity, PreEvent) {
    let identity = UserIdentity::default();
    *identity.inner.write() = Identity::generate("test-only", 2).unwrap();
    let event = PreEvent {
        pubkey: identity.public_key().unwrap(),
        created_at: Unixtime::now(),
        kind: EventKind::Other(3063),
        tags: vec![
            Tag::new(&["i", "com.example.gossip"]),
            Tag::new(&["version", "0.15.0"]),
            Tag::new(&["f", "darwin-arm64"]),
            Tag::new(&["m", "application/x-mach-binary"]),
            Tag::new(&["x", &"a".repeat(64)]),
            Tag::new(&["sha512", &"b".repeat(128)]),
            Tag::new(&["commit", &"c".repeat(40)]),
            Tag::new(&["L", "gossip.build-attestation.v1"]),
            Tag::new(&["l", "rebuild", "gossip.build-attestation.v1"]),
            Tag::new(&["nonce", "0", "0"]),
        ],
        content: String::new(),
    };
    (identity, event)
}

fn assert_work(event: &Event, bits: u8) {
    event.verify(None).expect("valid event ID and signature");
    let mut nonces = event.tags.iter().filter(|tag| tag.tagname() == "nonce");
    let nonce = nonces.next().expect("NIP-13 nonce tag");
    assert!(nonces.next().is_none(), "replace the stale nonce tag");
    assert!(nonce.get_index(1).parse::<u64>().is_ok());
    assert_eq!(nonce.get_index(2), bits.to_string());
    let mut leading_zeros = 0;
    for byte in event.id.0 {
        leading_zeros += byte.leading_zeros();
        if byte != 0 {
            break;
        }
    }
    assert!(leading_zeros >= u32::from(bits));
    assert_eq!(committed_work(event), bits);
}

#[tokio::test]
async fn attestation_pow_mines_and_signs_a_kind_3063_event() {
    let (identity, input) = fixture();
    let event = identity
        .sign_event_with_pow(input.clone(), 10, None)
        .await
        .unwrap();
    assert_work(&event, 10);
    assert_eq!(event.kind, input.kind);
    assert_eq!(event.pubkey, input.pubkey);
    assert_eq!(event.content, input.content);
    assert_eq!(
        &event.tags[..event.tags.len() - 1],
        &input.tags[..input.tags.len() - 1]
    );
}

#[tokio::test]
async fn attestation_pow_counts_a_nonce_larger_than_u32() {
    let (identity, mut input) = fixture();
    let mut nonce = u64::from(u32::MAX) + 1;
    loop {
        *input.tags.last_mut().unwrap() = Tag::new(&["nonce", &nonce.to_string(), "10"]);
        let id = input.hash().unwrap();
        if id.0[0] == 0 && id.0[1] < 64 {
            break;
        }
        nonce += 1;
    }
    assert_work(&identity.sign_event(input).await.unwrap(), 10);
}

#[tokio::test]
async fn attestation_pow_accepts_normal_priority_and_explicit_threads() {
    let (identity, input) = fixture();
    let options = MiningOptions {
        priority: Some(MiningPriority::Normal),
        threads: NonZeroUsize::new(2),
    };
    let event = identity
        .sign_event_with_pow_options(input, 10, options, None)
        .await
        .unwrap();
    assert_work(&event, 10);
}

#[tokio::test]
#[ignore = "variable wall time; run explicitly on the machine being measured"]
async fn attestation_pow_timing() {
    let bits = std::env::var("GOSSIP_TEST_POW_BITS")
        .map(|value| value.parse::<u8>().expect("valid PoW difficulty"))
        .unwrap_or(20);
    assert!((1..=ATTESTATION_MIN_BITS).contains(&bits));
    let samples = std::env::var("GOSSIP_TEST_POW_SAMPLES")
        .map(|value| value.parse::<u8>().expect("valid sample count"))
        .unwrap_or(3);
    assert!(samples > 0, "timing test needs at least one sample");
    let options = MiningOptions {
        priority: std::env::var_os("GOSSIP_TEST_POW_NORMAL_PRIORITY")
            .map(|_| MiningPriority::Normal),
        threads: std::env::var("GOSSIP_TEST_POW_THREADS")
            .ok()
            .map(|value| value.parse().expect("positive worker count")),
    };
    for sample in 1..=samples {
        let (identity, input) = fixture();
        let start = Instant::now();
        let event = identity
            .sign_event_with_pow_options(input, bits, options, None)
            .await
            .unwrap();
        let elapsed = start.elapsed();
        assert_work(&event, bits);
        println!(
            "{bits} bits, sample {sample}: {:.3} s",
            elapsed.as_secs_f64()
        );
    }
}
