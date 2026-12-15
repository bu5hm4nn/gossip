use super::{login, Command};
use gossip_lib::build_attestation::{self, AttestationDraft};
use gossip_lib::proof_of_work::ATTESTATION_MIN_BITS;
use gossip_lib::{Error, ErrorKind, GLOBALS};
use std::env;
use std::fs::File;
use std::io::{self, Read, Write};
use std::num::NonZeroUsize;

pub(crate) const DRAFT_COMMAND_NAME: &str = "draft_build_attestation";
pub(super) const DRAFT: Command = Command {
    cmd: DRAFT_COMMAND_NAME,
    usage_params: "[--version VERSION]",
    desc: "write unsigned kind-3063 rebuild attestation JSON for this executable",
};
pub(super) const SIGN: Command = Command {
    cmd: "sign_build_attestation",
    usage_params: "[--threads N] <draft.json|->",
    desc: "mine and sign a kind-3063 rebuild draft with the active profile; do not publish",
};

pub(crate) fn draft(mut args: env::Args) -> Result<(), Error> {
    let version = match args.next().as_deref() {
        None => env!("CARGO_PKG_VERSION").to_owned(),
        Some("--version") => match args.next() {
            Some(version) if args.next().is_none() => version,
            _ => return DRAFT.usage("Expected --version VERSION".to_owned()),
        },
        Some(_) => return DRAFT.usage("Unknown argument".to_owned()),
    };
    let draft = build_attestation::draft_current_executable(&version, env!("GIT_HASH"))?;
    write_json(&draft)
}

pub(super) async fn sign(mut args: env::Args) -> Result<(), Error> {
    let (threads, input) = match args.next() {
        Some(flag) if flag == "--threads" => {
            let threads = args
                .next()
                .and_then(|value| value.parse::<NonZeroUsize>().ok());
            let Some(threads) = threads else {
                return SIGN.usage("--threads needs a positive integer".to_owned());
            };
            (Some(threads), args.next())
        }
        input => (None, input),
    };
    let Some(input) = input.filter(|_| args.next().is_none()) else {
        return SIGN.usage("Expected one draft filename or - for stdin".to_owned());
    };
    let draft = if input == "-" {
        read_draft(io::stdin().lock())?
    } else {
        read_draft(File::open(input)?)?
    };

    let identity = &GLOBALS.identity;
    let Some(author) = identity
        .public_key()
        .filter(|_| identity.can_sign_if_unlocked())
    else {
        return Err(ErrorKind::IdentityCannotSign.into());
    };
    eprintln!("Preparing {ATTESTATION_MIN_BITS}-bit proof of work at normal priority. Press Ctrl+C to cancel.");
    let mined = build_attestation::mine_attestation(draft, author, threads).await?;
    login().await?;
    let event = build_attestation::sign_mined_attestation(identity, mined).await?;
    write_json(&event)
}

fn read_draft(input: impl Read) -> Result<AttestationDraft, Error> {
    const MAX_DRAFT_BYTES: u64 = 64 * 1024;
    let mut bytes = Vec::new();
    input.take(MAX_DRAFT_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_DRAFT_BYTES {
        return Err(Error::from("Attestation draft exceeds 64 KiB"));
    }
    Ok(serde_json::from_slice(&bytes)?)
}

fn write_json(output: &impl serde::Serialize) -> Result<(), Error> {
    let mut stdout = io::stdout().lock();
    serde_json::to_writer_pretty(&mut stdout, output)?;
    writeln!(stdout)?;
    stdout.flush()?;
    Ok(())
}
