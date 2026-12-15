FROM rust:1.100.1-bookworm@sha256:49b7b30d7c9511319995d1d5f6ad7a1859588064d6d8cb67dac487c548d71d86 AS builder

# Pin Debian inputs separately from the base image. Snapshot metadata still
# uses Debian archive signing keys; only expiration checks are disabled.
RUN rm -f /etc/apt/sources.list.d/debian.sources \
    && printf '%s\n' \
       'deb [check-valid-until=no] https://snapshot.debian.org/archive/debian/20261128T000000Z/ bookworm main' \
       'deb [check-valid-until=no] https://snapshot.debian.org/archive/debian-security/20261128T000000Z/ bookworm-security main' \
       > /etc/apt/sources.list \
    && apt-get update \
    && apt-get install --no-install-recommends -y libfontconfig1-dev pkg-config python3 xz-utils \
    && rm -rf /var/lib/apt/lists/*

# cargo-deb v3.8.0, from the project's GitHub release (Linux x86-64).
RUN curl -fsSLo /tmp/cargo-deb.deb https://github.com/kornelski/cargo-deb/releases/download/v3.8.0/cargo-deb_3.8.0-1_amd64.deb \
    && echo 'c6bd0a4affaa232814cc615b2597457f1d44fdfe1c8ebd643f3a491a1f244040  /tmp/cargo-deb.deb' | sha256sum -c - \
    && dpkg-deb -x /tmp/cargo-deb.deb / \
    && rm /tmp/cargo-deb.deb

COPY packaging/install-release-rust.py /tmp/install-release-rust.py
RUN python3 /tmp/install-release-rust.py x86_64-unknown-linux-gnu /opt/release-rustup
ENV PATH=/opt/release-rustup/toolchains/1.100.1-x86_64-unknown-linux-gnu/bin:$PATH

WORKDIR /gossip
COPY . .
ARG GOSSIP_BUILD_COMMIT
ARG SOURCE_DATE_EPOCH
# Fixed in-container source and dependency paths keep Rust paths stable
# regardless of the host checkout and Cargo cache locations.
ENV CARGO_HOME=/usr/local/cargo TZ=UTC LC_ALL=C
RUN test -n "$GOSSIP_BUILD_COMMIT" && test -n "$SOURCE_DATE_EPOCH" \
    && cargo fetch --locked --target x86_64-unknown-linux-gnu
# cargo-deb's built-in xz encoder auto-detects host parallelism. Use the
# image's xz in single-threaded mode for a fixed archive encoding.
RUN --network=none flavor=$(cat packaging/release-flavor) \
    && case "$flavor" in ''|*[!a-z0-9]*) echo 'Invalid packaging/release-flavor' >&2; exit 1;; esac \
    && GOSSIP_RELEASE_FLAVOR="$flavor" cargo build --frozen --release -p gossip --features lang-cjk \
    && mkdir /packages \
    && version=$(awk -F '"' '/^version = / { print $2; exit }' gossip-bin/Cargo.toml) \
    && test -n "$version" \
    && XZ_DEFAULTS= XZ_OPT=--threads=1 cargo deb -p gossip --no-build \
       --compress-type xz --compress-system --output "/packages/gossip-$version-$flavor-linux-x86_64.deb"

FROM scratch AS export
COPY --from=builder /packages/*.deb /
