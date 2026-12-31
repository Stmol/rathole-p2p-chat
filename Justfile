# Fail fast: a failing step (a failed build, a failed codesign) must abort the
# recipe instead of letting a later step run against a stale or unsigned binary.
set shell := ["bash", "-euo", "pipefail", "-c"]

log_dir := "target/debug/rathole-logs"
host := `rustc --print host-tuple`
binary := "target/" + host + "/debug/rathole"
client := if os() == "macos" { "target/debug/signed/rathole" } else { binary }

run:
    mkdir -p "{{log_dir}}"
    RATHOLE_LOG_FILE="{{log_dir}}/rathole-$(date +%Y%m%d-%H%M%S).jsonl" cargo run

alias r := run

# Keep Cargo's linker signature separate from the verified macOS client.
build-client:
    #!/bin/bash
    set -euo pipefail
    cargo build --locked --bin rathole --target-dir target --target {{quote(host)}}
    if [[ "{{os()}}" != macos ]]; then
        exit 0
    fi

    identifier=${RATHOLE_CODESIGN_IDENTIFIER-org.rathole.rathole.dev}
    identity=${APPLE_CODESIGN_IDENTITY-Rathole Local Development}
    if [[ -z $identifier || -z $identity || $identity == - ]]; then
        echo 'Rathole requires a signing certificate and a nonempty code signing identifier.' >&2
        exit 1
    fi

    # An existing client can keep running while the next build is signed.
    output={{quote(client)}}
    mkdir -p "$(dirname "$output")"
    staging=$(mktemp -d "$output.XXXXXXXX")
    trap 'rm -f "$staging/rathole"; rmdir "$staging"' EXIT
    cp {{quote(binary)}} "$staging/rathole"
    codesign --force --timestamp=none --sign "$identity" --identifier "$identifier" "$staging/rathole"
    codesign --verify --strict "$staging/rathole"
    mv -f "$staging/rathole" "$output"

dev: build-client
    mkdir -p "{{log_dir}}"
    RATHOLE_STORAGE_PROFILE=dev RATHOLE_LOG_FILE="{{log_dir}}/rathole-dev-$(date +%Y%m%d-%H%M%S).jsonl" {{quote(client)}}

alias d := dev

run-relay:
    mkdir -p "{{log_dir}}"
    RATHOLE_IROH_PATH_MODE=relay-only RATHOLE_LOG_FILE="{{log_dir}}/rathole-relay-$(date +%Y%m%d-%H%M%S).jsonl" cargo run

alias rr := run-relay

run-direct: build-client
    mkdir -p "{{log_dir}}"
    RATHOLE_IROH_PATH_MODE=direct-only RATHOLE_LOG_FILE="{{log_dir}}/rathole-direct-$(date +%Y%m%d-%H%M%S).jsonl" {{quote(client)}}

alias rd := run-direct
