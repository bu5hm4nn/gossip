# Gossip Commands

Gossip has a lot of command-line commands that can be run.  To run a command line command,
pass it to gossip on the command line, for example:

```
$ gossip wgpu_renderer true
```

Most command line commands do something and then exit, rather than running the GUI program.

This file may not be up to date. You can see the list of all the commands with `gossip help`.

You can see the details of a particular command with `gossip help <command>`.

Gossip logging goes to stderr, while command output goes to stdout.

## Import a read-only identity

`gossip import_public_key <npub-or-hex>` saves a public key to the current
profile and exits without starting the GUI. It does not grant signing access
or replace an existing private key or remote signer. Use `gossip keys` to
check the imported identity.

For a desktop test, create a fresh directory and use it for both commands:

```sh
export GOSSIP_DIR="$(mktemp -d)"
export GOSSIP_PROFILE=installer-test
gossip import_public_key '<npub-or-hex>'
gossip offline
```

Run this in a separate shell so normal launches keep using your usual profile.

## Commands that launch the GUI program

### login

login on the command line before starting the gossip GUI.

**usage**:   `gossip login`

### rapid

Use much faster disk access. A crash can corrupt your local data, unless your filesystem preserves write ordering.

**usage**:   `gossip rapid`

Unlike all the other commands, you can pass one more command after rapid like this:

**usage**:   `gossip rapid <command>`

### offline

Start gossip in offline mode.

**usage**:   `gossip offline`

### theme

Start gossip with the selected theme

**usage**:  `gossip theme <dark | light>`

## Commands that operate in the terminal and then exit

### Draft and sign a build attestation

See [Attest a Gossip build on Nostr](BUILD_ATTESTATIONS.md) for the full workflow.

```sh
gossip draft_build_attestation > draft.json
gossip sign_build_attestation draft.json > signed.json
```

`draft_build_attestation [--version VERSION]` hashes the running executable and
writes unsigned kind-3063 JSON. It needs no profile or keys. The Cargo version
is the default; use `--version` if the NIP-82 release publishes a different one.
The command requires a supported platform and a full Git commit recorded at build time.

`sign_build_attestation [--threads N] <draft.json|->` accepts a file or stdin.
It mines 30-bit PoW at normal priority using all available CPU cores by default,
then uses the same password prompt as `gossip login` to unlock the active profile
for signing. It writes signed JSON to stdout without importing or publishing it.
Prompts and mining status do not go to stdout.

### add_person_list

Createe a new person list with the given name.

**usage**:  `gossip add_person_list <listname>`

### backdate_eose

Backdate last_general_eose_at by 24 hours for every relay. This will usually cause gossip to refetch recent things.
**usage**:  `gossip backdate_eose`

### bech32_decode

Decode the bech32 string.

**usage**:  `gossip bech32_decode <bech32string>`

### bech32_encode_naddr

Encode an event address (parameterized replaceable event link).

**usage**:  `gossip bech32_encode_naddr <kind> <pubkeyhex> <d> [<relayurl>, ...]`

### clear_timeouts

clear relay avoidance timeouts.

**usage**:  `gossip clear_timeouts`

### decrypt

Decrypt the ciphertext from the pubkeyhex.

**usage**:  `gossip decrypt <pubkeyhex> <ciphertext>`

### delete_spam_by_content

Delete all feed-displayable events with content matching the substring (including giftwraps).

**usage**:  `gossip delete_spam_by_content`

### delete_relay

Delete a relay record from storage. Be aware any event referencing it will cause it to be recreated.

**usage**:  `gossip delete_relay <relayurl>`

### dpi

Override the DPI setting.

**usage**:  `gossip dpi <dpi>`

### events_of_kind

Print IDs of all events of kind=<kind>

**usage**:  `gossip events_of_kind <kind>`

### events_of_pubkey

Print IDs of all events of pubkey=<pubkeyhex>

**usage**:  `gossip events_of_pubkey <pubkeyhex>`

### events_of_pubkey_and_kind

Print IDs of all events from <pubkeyhex> of kind=<kind>

**usage**:  `gossip events_of_pubkey_and_kind <pubkeyhex> <kind>`

### export_encrypted_key

Export the encrypted private key

**usage**:  `gossip export_encrypted_key`

### force_migration_level

Force the migration level. This is DANGEROUS and can easily corrupt your data.

**usage**:  `gossip force_migration_level <level>`

### giftwraps

Decrypt all of your giftwraps

**usage**:  `gossip giftwraps`

### help

Show this list.

**usage**:  `gossip help`

### import_encrypted_private_key

Import encrypted private key

**usage**:  `gossip import_encrypted_private_key <ncryptsec>`

### import_event

Verify and import a signed Nostr event into the active profile's local database.
This does not publish to relays. Public events do not require unlocking a key.

**usage**: `gossip import_event <event.json|event_json|->`

For example, `gossip import_event signed.json` reads a file. Use `-` to read stdin
or pass a quoted JSON object directly.

### print_event

Print the event (in JSON) from the database that has the given id

**usage**:  `gossip print_event <idhex>`

### print_followed

print every pubkey that is followed

**usage**:  `gossip print_followed`

### print_muted

print every pubkey that is muted

**usage**:  `gossip print_muted`

### print_person_lists

print every pubkey in every person list

**usage**:  `gossip print_person_lists`

### print_person

print the given person

**usage**:  `gossip print_person <pubkeyHexOrBech32>`

### print_person_relays

print all the person-relay records for the given person

**usage**:  `gossip print_person_relays <pubkeyhex>`

### print_relay

print the relay record

**usage**:  `gossip print_relay <url>`

### print_relays

print all the relay records

**usage**:  `gossip print_relays`

### print_seen_on

print the relays the event was seen on

**usage**:  `gossip print_seen_on <idhex>`

### reaction_stats

Show statistics on reactions

**usage**:  `gossip reaction_stats`

### rebuild_fof

Rebuild friends-of-friends (will rebuild next time gossip starts)

**usage**:  `gossip rebuild_fof`

### rebuild_indices

Rebuild all event-related indices

**usage**:  `gossip rebuild_indices`

### rename_person_list

Rename a person list

**usage**:  `gossip rename_person_list`

### reprocess_recent

Reprocess events that came during the last 24 hours

**usage**:  `gossip reprocess_recent`

### reprocess_relay_lists

Reprocess relay lists (including kind 3 contents)

**usage**:  `gossip reprocess_relay_lists`

### ungiftwrap

Unwrap the giftwrap event with the given ID and print the rumor (in JSON)

**usage**:  `gossip ungiftwrap <idhex>`

### verify

Verify if the given event signature is valid

**usage**:  `gossip verify <idhex>`

Note that gossip does not accept invalid events, so this old command probably has no practical use.

### verify_json

Verify if the passed in event JSON's signature is valid

**usage**:  `gossip verify_json <event_json>`

### wgpu_renderer

Enable/Disable the WGPU rendering backend

**usage**:  `gossip wgpu_renderer <true | false>`
