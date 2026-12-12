//! NIP-82 executable assets carrying an explicit Gossip rebuild claim.

use crate::comms::{RelayConnectionReason, RelayJob, ToMinionPayload, ToMinionPayloadDetail};
use crate::executable_hash::{self, ExecutableHashes};
use crate::filter_set::FilterSet;
use crate::{manager, proof_of_work, Error, PersonList, Relay, Storage, UserIdentity, GLOBALS};
use nostr_types::{Event, EventKind, Filter, Id, PreEvent, PublicKey, Tag, Unixtime};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::num::NonZeroUsize;
use std::sync::Arc;

pub const GOSSIP_APP_ID: &str = "com.github.bu5hm4nn.gossip";
/// The NIP-82 asset kind, also used for Gossip rebuild claims.
pub const ASSET_EVENT_KIND: EventKind = EventKind::Other(3063);
const NAMESPACE: &str = "gossip.build-attestation.v1";
pub(crate) const SUBSCRIPTION: &str = "build_attestations";
const LOGIN_REQUEST: u64 = 0;

/// A signer in the cached attestation snapshot.
pub struct AttestationSigner {
    pub event_id: Id,
    pub pubkey: PublicKey,
    pub name: String,
}

pub type AttestationSnapshot = Result<Vec<AttestationSigner>, String>;

#[derive(Clone, Copy)]
struct Lookup {
    request: u64,
    version: &'static str,
    commit: &'static str,
}

#[derive(Default)]
struct ViewState {
    lookup: Option<Lookup>,
    revision: u64,
    running: bool,
    snapshot: Option<Arc<AttestationSnapshot>>,
}

/// Shared results for login and About. The library owns loading and refreshing them.
#[derive(Default)]
pub struct BuildAttestations {
    state: RwLock<ViewState>,
}

impl BuildAttestations {
    /// Prepare the login count from local storage without waiting for the signer or Overlord.
    pub fn prepare_login(&'static self, version: &'static str, commit: &'static str) {
        self.track(LOGIN_REQUEST, version, commit);
    }

    pub fn login_count(&self) -> Option<usize> {
        self.snapshot(LOGIN_REQUEST)?
            .as_ref()
            .as_ref()
            .ok()
            .map(Vec::len)
    }

    /// A new request returns no snapshot until its background lookup completes.
    pub fn snapshot(&self, request: u64) -> Option<Arc<AttestationSnapshot>> {
        let state = self.state.read();
        if state.lookup?.request != request {
            return None;
        }
        state.snapshot.clone()
    }

    pub(crate) fn track(&'static self, request: u64, version: &'static str, commit: &'static str) {
        let mut state = self.state.write();
        state.lookup = Some(Lookup {
            request,
            version,
            commit,
        });
        state.snapshot = None;
        self.schedule_refresh(&mut state);
    }

    pub(crate) fn stop(&self) {
        let mut state = self.state.write();
        state.lookup = None;
        state.snapshot = None;
        state.revision = state.revision.wrapping_add(1);
    }

    pub(crate) fn refresh(&'static self) {
        let mut state = self.state.write();
        if state.lookup.is_some() {
            self.schedule_refresh(&mut state);
        }
    }

    fn schedule_refresh(&'static self, state: &mut ViewState) {
        state.revision = state.revision.wrapping_add(1);
        if !state.running {
            state.running = true;
            GLOBALS.runtime.spawn_blocking(move || self.load());
        }
    }

    fn load(&self) {
        loop {
            let (lookup, revision) = {
                let mut state = self.state.write();
                let Some(lookup) = state.lookup else {
                    state.running = false;
                    return;
                };
                (lookup, state.revision)
            };
            let snapshot = load_signers(lookup);
            let mut state = self.state.write();
            if state.revision == revision {
                state.snapshot = Some(Arc::new(snapshot));
                state.running = false;
                drop(state);
                GLOBALS.notify_ui_redraw.notify_waiters();
                return;
            }
            // Coalesce changes during a read, and don't publish results from an old request.
        }
    }
}

fn load_signers(lookup: Lookup) -> AttestationSnapshot {
    let events = GLOBALS
        .db()
        .get_current_build_attestations(lookup.version, lookup.commit)
        .map_err(|error| error.to_string())?;
    Ok(events
        .into_iter()
        .map(|event| AttestationSigner {
            event_id: event.id,
            pubkey: event.pubkey,
            name: crate::names::best_name_from_pubkey_lookup(&event.pubkey),
        })
        .collect())
}

/// The identity of a particular build. Use the NIP-82 release version, not the About label.
pub struct ExecutableBuild<'a> {
    pub app_id: &'a str,
    pub version: &'a str,
    pub platform: &'a str,
    pub commit: &'a str,
    pub hashes: &'a ExecutableHashes,
}

impl<'a> ExecutableBuild<'a> {
    /// Construct a query for the running Gossip executable when its hashes are available.
    pub fn current_gossip(version: &'a str, commit: &'a str) -> Option<Self> {
        Self::with_current_platform(version, commit, executable_hash::hashes()?.ok()?)
    }

    fn with_current_platform(
        version: &'a str,
        commit: &'a str,
        hashes: &'a ExecutableHashes,
    ) -> Option<Self> {
        let arch = match (std::env::consts::OS, std::env::consts::ARCH) {
            ("macos", "aarch64") => "darwin-arm64",
            ("macos", "x86_64") => "darwin-x86_64",
            ("windows", "aarch64") => "windows-aarch64",
            ("windows", "x86_64") => "windows-x86_64",
            ("linux", "aarch64") => "linux-aarch64",
            ("linux", "x86_64") => "linux-x86_64",
            _ => return None,
        };
        if version.trim().is_empty() || !lower_hex(commit, 40) {
            return None;
        }
        Some(Self {
            app_id: GOSSIP_APP_ID,
            version,
            platform: arch,
            commit,
            hashes,
        })
    }

    fn matches(&self, event: &Event) -> bool {
        valid_claim(event)
            && single_value(&event.tags, "i") == Some(self.app_id)
            && single_value(&event.tags, "version") == Some(self.version)
            && single_value(&event.tags, "f") == Some(self.platform)
            && single_value(&event.tags, "commit") == Some(self.commit)
            && single_value(&event.tags, "x") == Some(self.hashes.sha256.as_str())
            && single_value(&event.tags, "sha512") == Some(self.hashes.sha512.as_str())
    }
}

/// Reviewable kind-3063 JSON without a pubkey, event ID, or signature.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttestationDraft {
    kind: EventKind,
    created_at: Unixtime,
    tags: Vec<Tag>,
    content: String,
}

/// Build a draft from the running executable. Waits for the startup hash worker.
pub fn draft_current_executable(version: &str, commit: &str) -> Result<AttestationDraft, Error> {
    let hashes =
        executable_hash::wait_for_hashes().map_err(|error| Error::from(error.to_string()))?;
    let build =
        ExecutableBuild::with_current_platform(version, commit, hashes).ok_or_else(|| {
            Error::from(
                "Attestation needs a release version, full build commit, and supported platform",
            )
        })?;
    draft_for_build(&build, Unixtime::now())
}

fn draft_for_build(
    build: &ExecutableBuild<'_>,
    created_at: Unixtime,
) -> Result<AttestationDraft, Error> {
    let mime = executable_mime(build.platform)
        .ok_or_else(|| Error::from("Unsupported attestation platform"))?;
    let draft = AttestationDraft {
        kind: ASSET_EVENT_KIND,
        created_at,
        tags: vec![
            Tag::new(&["i", build.app_id]),
            Tag::new(&["version", build.version]),
            Tag::new(&["f", build.platform]),
            Tag::new(&["m", mime]),
            Tag::new(&["commit", build.commit]),
            Tag::new(&["x", &build.hashes.sha256]),
            Tag::new(&["sha512", &build.hashes.sha512]),
            Tag::new(&["L", NAMESPACE]),
            Tag::new(&["l", "rebuild", NAMESPACE]),
        ],
        content: String::new(),
    };
    Ok(draft)
}

/// Bind the draft to the author and mine it at normal priority before unlocking the key.
pub async fn mine_attestation(
    draft: AttestationDraft,
    author: PublicKey,
    threads: Option<NonZeroUsize>,
) -> Result<PreEvent, Error> {
    let event = draft.for_author(author)?;
    let options = proof_of_work::MiningOptions {
        priority: Some(proof_of_work::MiningPriority::Normal),
        threads,
    };
    proof_of_work::mine_event(event, proof_of_work::ATTESTATION_MIN_BITS, options, None).await
}

/// Sign a mined draft without changing any of the fields the proof of work commits to.
pub async fn sign_mined_attestation(
    identity: &UserIdentity,
    event: PreEvent,
) -> Result<Event, Error> {
    let id = event.hash()?;
    if !valid_claim_fields(event.kind, &event.tags, &event.content)
        || single_value(&event.tags, "i") != Some(GOSSIP_APP_ID)
        || !proof_of_work::meets_attestation_minimum_for_id(&id.0, &event.tags)
    {
        return Err(Error::from(
            "Attestation does not meet the signing requirements",
        ));
    }
    let signed = identity.sign_event(event).await?;
    signed.verify(None)?;
    if signed.id != id {
        return Err(Error::from("Signer changed the mined attestation"));
    }
    Ok(signed)
}

impl AttestationDraft {
    fn for_author(self, author: PublicKey) -> Result<PreEvent, Error> {
        if !valid_claim_fields(self.kind, &self.tags, &self.content)
            || single_value(&self.tags, "i") != Some(GOSSIP_APP_ID)
            || self.tags.iter().any(|tag| tag.tagname() == "nonce")
        {
            return Err(Error::from(
                "Expected an unsigned, unmined Gossip executable rebuild draft",
            ));
        }
        Ok(PreEvent {
            pubkey: author,
            kind: self.kind,
            created_at: self.created_at,
            tags: self.tags,
            content: self.content,
        })
    }
}

impl Storage {
    /// Look up claims for the running executable. Call off the UI thread: this
    /// may wait for startup hashing and then reads the local event database.
    pub fn get_current_build_attestations(
        &self,
        version: &str,
        commit: &str,
    ) -> Result<Vec<Event>, Error> {
        let hashes =
            executable_hash::wait_for_hashes().map_err(|error| Error::from(error.to_string()))?;
        let build = ExecutableBuild::with_current_platform(version, commit, hashes)
            .ok_or_else(|| Error::from("This build does not have attestation metadata"))?;
        self.get_build_attestations(&build)
    }

    /// Return verified, non-deleted claims for this build from the profile's direct follows.
    /// Results are newest first, with only the newest matching claim per signing key.
    pub fn get_build_attestations(&self, build: &ExecutableBuild<'_>) -> Result<Vec<Event>, Error> {
        let mut filter = filter_for_digest(build.hashes.sha256.clone());
        filter.authors = self
            .get_people_in_list(PersonList::Followed)?
            .into_iter()
            .map(|(author, _)| author)
            .collect();
        if filter.authors.is_empty() {
            return Ok(Vec::new());
        }
        let candidates = self.find_events_by_filter(&filter, |event| build.matches(event))?;
        newest_per_author(candidates, |event| {
            Ok(event.verify(None).is_ok() && self.get_deletions(event)?.is_empty())
        })
    }
}

fn newest_per_author(
    mut candidates: Vec<Event>,
    mut is_visible: impl FnMut(&Event) -> Result<bool, Error>,
) -> Result<Vec<Event>, Error> {
    candidates.sort_unstable_by(|a, b| b.created_at.cmp(&a.created_at).then(a.id.cmp(&b.id)));
    let mut seen = HashSet::<PublicKey>::new();
    let mut events = Vec::new();
    for event in candidates {
        if !seen.contains(&event.pubkey) && is_visible(&event)? {
            seen.insert(event.pubkey);
            events.push(event);
        }
    }
    Ok(events)
}

pub(crate) fn filter_for_digest(sha256: String) -> Filter {
    let mut filter = Filter {
        kinds: vec![ASSET_EVENT_KIND],
        ..Default::default()
    };
    filter.set_tag_values('x', vec![sha256]);
    filter
}

pub(crate) async fn fetch() -> Result<(), Error> {
    if GLOBALS.db().read_setting_offline() {
        return Ok(());
    }
    let relays = Relay::choose_relay_urls(Relay::READ, |_| true)?;
    if relays.is_empty() {
        return Ok(());
    }
    let hashes = tokio::task::spawn_blocking(executable_hash::wait_for_hashes)
        .await?
        .map_err(|error| Error::from(error.to_string()))?;
    manager::run_jobs_on_all_relays(
        relays,
        vec![RelayJob {
            reason: RelayConnectionReason::FetchBuildAttestations,
            payload: ToMinionPayload {
                job_id: rand::random(),
                detail: ToMinionPayloadDetail::Subscribe(FilterSet::BuildAttestations(
                    hashes.sha256.clone(),
                )),
            },
        }],
    );
    Ok(())
}

pub(crate) fn is_claim(event: &Event) -> bool {
    event.kind == ASSET_EVENT_KIND && has_rebuild_label(&event.tags)
}

pub(crate) fn valid_claim(event: &Event) -> bool {
    valid_claim_fields(event.kind, &event.tags, &event.content)
        && proof_of_work::meets_attestation_minimum(event)
}

fn valid_claim_fields(kind: EventKind, tags: &[Tag], content: &str) -> bool {
    kind == ASSET_EVENT_KIND
        && content.is_empty()
        && has_rebuild_label(tags)
        && tags
            .iter()
            .any(|tag| tag.tagname() == "L" && tag.get_index(1) == NAMESPACE)
        && single_value(tags, "i").is_some()
        && single_value(tags, "version").is_some()
        && single_value(tags, "f")
            .and_then(executable_mime)
            .is_some_and(|mime| single_value(tags, "m") == Some(mime))
        && single_value(tags, "commit").is_some_and(|value| lower_hex(value, 40))
        && single_value(tags, "x").is_some_and(|value| lower_hex(value, 64))
        && single_value(tags, "sha512").is_some_and(|value| lower_hex(value, 128))
}

fn has_rebuild_label(tags: &[Tag]) -> bool {
    tags.iter().any(|tag| {
        tag.tagname() == "l" && tag.get_index(1) == "rebuild" && tag.get_index(2) == NAMESPACE
    })
}

fn executable_mime(platform: &str) -> Option<&'static str> {
    let (os, arch) = platform.split_once('-')?;
    if arch.is_empty() {
        return None;
    }
    match os {
        "linux" => Some("application/x-executable"),
        "darwin" => Some("application/x-mach-binary"),
        "windows" => Some("application/vnd.microsoft.portable-executable"),
        _ => None,
    }
}

fn single_value<'a>(tags: &'a [Tag], name: &str) -> Option<&'a str> {
    let mut tags = tags.iter().filter(|tag| tag.tagname() == name);
    let value = tags.next()?.get_opt_index(1)?;
    (!value.trim().is_empty() && tags.next().is_none()).then_some(value)
}

fn lower_hex(value: &str, len: usize) -> bool {
    value.len() == len
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::misc::Private;
    use nostr_types::Identity;

    fn hashes() -> ExecutableHashes {
        ExecutableHashes {
            sha256: "a".repeat(64),
            sha512: "b".repeat(128),
        }
    }

    async fn claim(time: Unixtime, hashes: &ExecutableHashes, identity: &Identity) -> Event {
        identity
            .sign_event(PreEvent {
                pubkey: identity.public_key().unwrap(),
                created_at: time,
                kind: ASSET_EVENT_KIND,
                tags: vec![
                    Tag::new(&["i", GOSSIP_APP_ID]),
                    Tag::new(&["version", "0.15.0"]),
                    Tag::new(&["f", "linux-x86_64"]),
                    Tag::new(&["m", "application/x-executable"]),
                    Tag::new(&["commit", &"c".repeat(40)]),
                    Tag::new(&["x", &hashes.sha256]),
                    Tag::new(&["sha512", &hashes.sha512]),
                    Tag::new(&["L", NAMESPACE]),
                    Tag::new(&["l", "rebuild", NAMESPACE]),
                    Tag::new(&["nonce", "4294967296", "30"]),
                ],
                content: String::new(),
            })
            .await
            .unwrap()
    }

    fn build<'a>(hashes: &'a ExecutableHashes, commit: &'a str) -> ExecutableBuild<'a> {
        ExecutableBuild {
            app_id: GOSSIP_APP_ID,
            version: "0.15.0",
            platform: "linux-x86_64",
            commit,
            hashes,
        }
    }

    #[test]
    fn login_count_is_available_from_the_login_snapshot_only() {
        let attestations = BuildAttestations::default();
        let mut lookup = Lookup {
            request: LOGIN_REQUEST,
            version: "0.15.0",
            commit: "fixture",
        };
        attestations.state.write().lookup = Some(lookup);
        assert!(attestations.login_count().is_none());
        attestations.state.write().snapshot = Some(Arc::new(Ok(Vec::new())));
        assert_eq!(attestations.login_count(), Some(0));
        lookup.request = 1;
        attestations.state.write().lookup = Some(lookup);
        assert!(attestations.login_count().is_none());
    }

    #[test]
    fn snapshot_is_visible_only_to_its_completed_request() {
        let attestations = BuildAttestations::default();
        attestations.state.write().lookup = Some(Lookup {
            request: 2,
            version: "0.15.0",
            commit: "fixture",
        });
        assert!(attestations.snapshot(2).is_none());
        attestations.state.write().snapshot = Some(Arc::new(Ok(Vec::new())));
        assert!(attestations.snapshot(1).is_none());
        assert!(attestations.snapshot(2).unwrap().as_ref().is_ok());
        attestations.stop();
        assert!(attestations.snapshot(2).is_none());
    }

    #[tokio::test]
    async fn draft_round_trips_and_requires_work_before_signing() {
        let hashes = hashes();
        let commit = "c".repeat(40);
        let build = build(&hashes, &commit);
        let draft = draft_for_build(&build, Unixtime(123)).unwrap();
        let json = serde_json::to_value(draft).unwrap();
        assert_eq!(json["kind"], 3063);
        assert_eq!(json["created_at"], 123);
        for field in ["pubkey", "id", "sig"] {
            assert!(json.get(field).is_none());
        }
        let identity = UserIdentity::default();
        *identity.inner.write() = Identity::generate("test-only", 2).unwrap();
        let author = identity.public_key().unwrap();
        let draft: AttestationDraft = serde_json::from_value(json).unwrap();
        let input = draft.for_author(author).unwrap();
        assert_eq!(input.pubkey, author);
        assert_eq!(single_value(&input.tags, "x"), Some(hashes.sha256.as_str()));
        assert_eq!(
            single_value(&input.tags, "sha512"),
            Some(hashes.sha512.as_str())
        );
        assert!(sign_mined_attestation(&identity, input).await.is_err());
    }

    #[tokio::test]
    async fn invalid_draft_is_rejected_before_mining() {
        let hashes = hashes();
        let commit = "c".repeat(40);
        let mut draft = draft_for_build(&build(&hashes, &commit), Unixtime(123)).unwrap();
        draft.tags.push(Tag::new(&["x", &hashes.sha256]));
        let identity = Identity::generate("test-only", 2).unwrap();
        let author = identity.public_key().unwrap();
        assert!(mine_attestation(draft, author, None).await.is_err());
    }

    #[tokio::test]
    async fn discovery_uses_sha256_but_matching_also_requires_local_build_identity() {
        let hashes = hashes();
        let commit = "c".repeat(40);
        let mut build = build(&hashes, &commit);
        let identity = Identity::generate("test-only", 2).unwrap();
        let mut event = claim(Unixtime::now(), &hashes, &identity).await;
        let filter = serde_json::to_value(filter_for_digest(hashes.sha256.clone())).unwrap();
        assert_eq!(
            filter,
            serde_json::json!({"kinds": [3063], "#x": [hashes.sha256]})
        );

        // The matching logic assumes a separately verified event. Inject a 30-bit
        // ID here to exercise validation without minutes of mining in routine tests.
        event.id = Id([0; 32]);
        assert!(build.matches(&event));
        build.version = "0.15.1";
        assert!(!build.matches(&event));
        build.version = "0.15.0";
        let sha512 = event
            .tags
            .iter_mut()
            .find(|tag| tag.tagname() == "sha512")
            .unwrap();
        sha512.set_index(1, "e".repeat(128));
        assert!(!build.matches(&event));
    }

    #[tokio::test]
    async fn selects_one_visible_claim_per_author() {
        let hashes = hashes();
        let alice = Identity::generate("test-only", 2).unwrap();
        let bob = Identity::generate("test-only", 2).unwrap();
        let hidden = claim(Unixtime(4), &hashes, &alice).await;
        let newest = claim(Unixtime(3), &hashes, &alice).await;
        let other = claim(Unixtime(2), &hashes, &bob).await;
        let duplicate = claim(Unixtime(1), &hashes, &alice).await;
        let visible = newest_per_author(
            vec![duplicate, other.clone(), hidden.clone(), newest.clone()],
            |event| Ok(event.id != hidden.id),
        )
        .unwrap();
        assert_eq!(visible, vec![newest, other]);
    }

    #[tokio::test]
    async fn ingest_rejects_an_underworked_claim_and_lookup_cannot_count_it() {
        let db = crate::storage::test_storage();
        db.init().await.unwrap();
        let hashes = hashes();
        let commit = "c".repeat(40);
        let identity = Identity::generate("test-only", 2).unwrap();
        let mut event = claim(Unixtime::now(), &hashes, &identity).await;
        // Force the missing-work case without relying on a random event ID.
        event.tags.retain(|tag| tag.tagname() != "nonce");
        let event = identity
            .sign_event(PreEvent {
                pubkey: event.pubkey,
                created_at: event.created_at,
                kind: event.kind,
                tags: event.tags,
                content: event.content,
            })
            .await
            .unwrap();
        db.add_person_to_list(&event.pubkey, PersonList::Followed, Private(false), None)
            .unwrap();
        crate::process::process_new_event(&event, None, None, true, false)
            .await
            .unwrap();
        assert!(!db.has_event(event.id).unwrap());
        // Even a raw local import cannot bypass the lookup's policy.
        db.write_event(&event, None).await.unwrap();
        assert!(db.has_event(event.id).unwrap());
        assert!(db
            .get_build_attestations(&build(&hashes, &commit))
            .unwrap()
            .is_empty());
    }
}
