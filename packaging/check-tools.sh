# Shared reporting for Bash release preflights. Source this file.
missing_tools=0

check_requirement() {
    local name=$1 guidance=$2
    shift 2
    if "$@" >/dev/null 2>&1; then
        printf '[ok] %s\n' "$name"
    else
        printf '[missing or incompatible] %s: %s\n' "$name" "$guidance" >&2
        missing_tools=$((missing_tools + 1))
    fi
}

check_executable() {
    check_requirement "$1" "$2" command -v "$1"
}

check_cargo() {
    check_requirement Cargo 'Install a native Rust toolchain with Cargo (for rustup, select an installed native toolchain).' cargo --version
}

finish_preflight() {
    (( missing_tools == 0 ))
}
