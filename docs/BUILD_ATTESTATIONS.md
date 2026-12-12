# Attest a Gossip build on Nostr

A build attestation is a signed claim that **you independently built one Gossip executable** for one OS and architecture. Gossip compares that claim to the executable it is running. A matching claim does not verify the installer, prove that you ran the compiler, or establish that the build is safe.

## 1. Build the executable

Check out the exact source commit or verified release tag you want to rebuild. To reproduce an official package, use the [pinned release recipes and prerequisites](REPRODUCIBLE_RELEASES.md#rebuild-and-attest-to-one-platform):

```sh
cargo package-release --check
cargo package-release
```

If you have the release candidate and want to check the package bytes too, run `cargo package-release --compare /path/to/release-candidates` **instead of** the second command. A plain `cargo build --locked --release -p gossip` also builds an executable you can attest, but it may not match the packaged release.

Use the actual executable from your build: `gossip` on Linux, `gossip.exe` on Windows, or `Gossip.app/Contents/MacOS/gossip-bin` in the packaged macOS app. Do not pass the `.deb`, `.dmg`, `.msi`, macOS launcher, or `payload.sha512`. If packaging, stripping, or platform signing changes the executable bytes, the changed executable needs its own claim. For an exact match, attest the same bytes that the viewer will run.

## 2. Draft and review the event

Run the binary you built. This example uses a shell variable so the **same file** can be launched again to check the result:

```sh
GOSSIP_BIN=/path/to/locally-built/gossip
"$GOSSIP_BIN" draft_build_attestation > draft.json
```

The command uses no profile, private key, or network connection. It hashes the running executable and records the compiled source commit, platform, and Cargo version. Review those fields before signing. The version that Gossip matches is the Cargo package version, not the flavored or branch-suffixed version shown in About. Use the default when attesting a build that Gossip itself should recognize.

If you cannot run the executable, for example after a cross-build, draft from the file with Python 3.11+ instead. Substitute its actual version, source commit, and NIP-82 platform:

```sh
python3 packaging/attest-nostr.py \
  --version 0.15.0 --commit "$(git rev-parse HEAD)" --target darwin-x86_64 \
  /path/to/Gossip.app/Contents/MacOS/gossip-bin draft.json
```

## 3. Mine proof of work and sign

Use Gossip with the profile whose Nostr key should sign the claim. It does not have to be the binary you just built; it signs the draft you give it.

```sh
gossip sign_build_attestation draft.json > signed.json
```

The signing command binds the event to the active profile’s public key and mines **30-bit [NIP-13 proof of work](https://github.com/nostr-protocol/nips/blob/master/13.md)**. It uses normal priority and all available CPU cores by default; add `--threads 4` before `draft.json` to limit it to four workers. Mining can take many minutes, and runs on the same machine can finish at very different times. Press Ctrl+C to cancel. After mining, Gossip uses its usual terminal login prompt to unlock the signer if needed. Only proceed once the command has completed successfully.

Gossip requires exactly one `nonce` tag declaring **at least 30 bits**. The event ID must have at least as many leading zero bits as the full declared target. This requirement is for rebuild attestations, not ordinary NIP-82 assets. PoW raises the cost of spam; it does not verify a rebuild. Do not edit or re-sign the resulting event: changing its author, timestamp, tags, or content invalidates the existing ID, PoW, and signature.

## 4. Publish or test locally

The signing command does not send anything to relays. Use a Nostr tool that can publish the signed event unchanged. For example, [`nak`](https://github.com/fiatjaf/nak) uses the event author’s NIP-65 write relays with `--outbox`; `jq -c` only compacts the JSON onto one line:

```sh
jq -c . signed.json | nak event --outbox
```

You can append a relay URL to publish there as well. Gossip checks the viewer’s configured read relays, so a shared relay can help viewers find the claim. Check that at least one intended relay accepted it, and do not pass flags that edit or re-sign the event. A relay may omit or drop an event, so “none seen” does not mean none were published.

For a local test without publishing, import the event into the **viewing** Gossip profile:

```sh
gossip import_event signed.json
```

Then open **Help → About** in the exact executable you attested. The viewing profile must directly follow the signing key. If you are testing with two profiles, sign with the builder profile and import with the viewing profile. Recompiling or replacing the executable between drafting and viewing can change its hash.

Click on an an attesting user's name in **Help → About** to inspect or copy the complete signed event. You can also open a cached attestation by searching **Search Local** for `kind:3063` or an attestation's `note1…` or `nevent1…` reference, even if it does not match the running build.

## Event format and what Gossip counts

The claim is a regular **kind `3063`** asset event using [draft NIP-82](https://github.com/nostr-protocol/nips/pull/1336), with a [NIP-32 self-label](https://github.com/nostr-protocol/nips/blob/master/32.md) that distinguishes a rebuild from ordinary asset metadata:

| Tags | Purpose |
| --- | --- |
| `i`, `version`, `f`, `m`, `commit` | Application ID (`com.github.bu5hm4nn.gossip`), release version, platform, executable MIME type, and full source commit. |
| `x`, `sha512` | SHA-256 for relay discovery; SHA-512 must also match the executable for the claim to count. |
| `L`, `l` | `L` declares `gossip.build-attestation.v1`; `l` labels this event `rebuild` in that namespace. This vocabulary is a Gossip convention, not part of NIP-82. |
| `nonce` | NIP-13 nonce and declared target, added before signing. |

A builder does not have to link to a maintainer’s kind `30063` release event. In NIP-82, the maintainer’s release points to its own asset events; a builder’s `3063` is a separate claim. The signed GitHub installer checksums and their GPG signature are also separate and are not inputs to this workflow.

About queries configured read relays by SHA-256 (`kind:3063`, `#x`). Gossip checks the signature, PoW, rebuild label, app ID, version, platform, commit, and both hashes locally. It displays at most one matching claim per directly followed signer, excluding observed deletions. The follow list stays local. The login footer shows a nonzero count from local storage without unlocking the signer or fetching attestations from relays.
