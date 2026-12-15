use crate::Error;
use nostr_types::{Event, PreEvent, Tag};
use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::Sender;
use std::thread;

/// Minimum NIP-13 target for executable rebuild attestations, not ordinary asset events.
pub const ATTESTATION_MIN_BITS: u8 = 30;

#[derive(Clone, Copy, Debug, Default)]
pub enum MiningPriority {
    #[default]
    Low,
    /// Keep the operating system's default priority for new worker threads.
    Normal,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct MiningOptions {
    /// Defaults to low priority.
    pub priority: Option<MiningPriority>,
    /// Defaults to the parallelism available to the process.
    pub threads: Option<NonZeroUsize>,
}

/// Mine an unsigned NIP-13 event. Set the author and all other fields before mining.
/// Do not change the result before signing, since that would invalidate the work.
pub async fn mine_event(
    input: PreEvent,
    target: u8,
    options: MiningOptions,
    progress: Option<Sender<u8>>,
) -> Result<PreEvent, Error> {
    tokio::task::spawn_blocking(move || mine(input, target, options, progress)).await?
}

fn mine(
    mut input: PreEvent,
    target: u8,
    options: MiningOptions,
    progress: Option<Sender<u8>>,
) -> Result<PreEvent, Error> {
    input.tags.retain(|tag| tag.tagname() != "nonce");
    input
        .tags
        .push(Tag::new(&["nonce", "0", &target.to_string()]));
    let index = input.tags.len() - 1;
    let threads = options
        .threads
        .or_else(|| thread::available_parallelism().ok())
        .map_or(1, NonZeroUsize::get);
    let low_priority = matches!(options.priority.unwrap_or_default(), MiningPriority::Low);
    let stop = AtomicBool::new(false);
    let best = AtomicU8::new(0);

    let result = thread::scope(|scope| -> Result<Option<PreEvent>, Error> {
        let mut workers = Vec::new();
        for worker in 0..threads {
            let mut candidate = input.clone();
            let stop = &stop;
            let best = &best;
            let progress = progress.as_ref();
            let handle = thread::Builder::new().spawn_scoped(scope, move || {
                if low_priority {
                    let _ = thread_priority::set_current_thread_priority(
                        thread_priority::ThreadPriority::Min,
                    );
                }
                let mut nonce = worker as u64;
                while !stop.load(Ordering::Relaxed) {
                    candidate.tags[index].set_index(1, nonce.to_string());
                    let id = candidate
                        .hash()
                        .inspect_err(|_| stop.store(true, Ordering::Relaxed))
                        .map_err(Error::from)?;
                    let work = leading_zero_bits(&id.0).min(u32::from(u8::MAX)) as u8;
                    if work >= target {
                        stop.store(true, Ordering::Relaxed);
                        if let Some(progress) = progress {
                            let _ = progress.send(work);
                        }
                        return Ok(Some(candidate));
                    }
                    if work > best.load(Ordering::Relaxed)
                        && work > best.fetch_max(work, Ordering::Relaxed)
                    {
                        if let Some(progress) = progress {
                            let _ = progress.send(work);
                        }
                    }
                    let Some(next) = nonce.checked_add(threads as u64) else {
                        break;
                    };
                    nonce = next;
                }
                Ok::<_, Error>(None)
            });
            match handle {
                Ok(handle) => workers.push(handle),
                Err(error) => {
                    stop.store(true, Ordering::Relaxed);
                    return Err(error.into());
                }
            }
        }
        let mut winner = None;
        for worker in workers {
            if let Some(event) = worker
                .join()
                .map_err(|_| Error::from("PoW worker panicked"))??
            {
                winner = Some(event);
            }
        }
        Ok(winner)
    })?;
    result.ok_or_else(|| Error::from("PoW nonce space exhausted"))
}

/// Count leading zero bits, capped by the event's declared NIP-13 target.
/// Callers must verify the event ID and signature separately.
pub fn committed_work(event: &Event) -> u8 {
    let Some(target) = event.tags.iter().find_map(nonce_target) else {
        return 0;
    };

    leading_zero_bits(&event.id.0).min(u32::from(target)) as u8
}

/// Check the PoW requirement for a rebuild attestation. The caller must also
/// verify the event ID, signature, and attestation fields.
pub fn meets_attestation_minimum(event: &Event) -> bool {
    meets_attestation_minimum_for_id(&event.id.0, &event.tags)
}

pub(crate) fn meets_attestation_minimum_for_id(id: &[u8; 32], tags: &[Tag]) -> bool {
    let mut nonces = tags.iter().filter(|tag| tag.tagname() == "nonce");
    let Some(target) = nonces.next().and_then(nonce_target) else {
        return false;
    };
    nonces.next().is_none()
        && target >= ATTESTATION_MIN_BITS
        && leading_zero_bits(id) >= u32::from(target)
}

fn nonce_target(tag: &Tag) -> Option<u8> {
    if tag.tagname() != "nonce" {
        return None;
    }
    // The miner uses a u64 nonce.
    tag.get_index(1).parse::<u64>().ok()?;
    tag.get_index(2).parse::<u8>().ok()
}

fn leading_zero_bits(id: &[u8; 32]) -> u32 {
    let mut zero_bits = 0;
    for &byte in id {
        zero_bits += byte.leading_zeros();
        if byte != 0 {
            break;
        }
    }
    zero_bits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attestation_requires_one_valid_nonce_and_at_least_30_committed_bits() {
        let mut id = [0; 32];
        id[3] = 2; // exactly 30 leading zero bits
        let valid = Tag::new(&["nonce", "4294967296", "30"]);
        assert!(meets_attestation_minimum_for_id(
            &id,
            std::slice::from_ref(&valid)
        ));
        assert!(!meets_attestation_minimum_for_id(&id, &[]));
        assert!(!meets_attestation_minimum_for_id(
            &id,
            &[valid.clone(), valid.clone()]
        ));
        for nonce in [
            Tag::new(&["nonce", "0"]),
            Tag::new(&["nonce", "invalid", "30"]),
            Tag::new(&["nonce", "0", "29"]),
            Tag::new(&["nonce", "0", "31"]),
        ] {
            assert!(!meets_attestation_minimum_for_id(&id, &[nonce]));
        }
        id[3] = 4; // exactly 29 leading zero bits
        assert!(!meets_attestation_minimum_for_id(&id, &[valid]));
    }
}
