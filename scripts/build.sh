#!/usr/bin/env bash
# Build and test. Linux / WSL with the Solana CLI installed, from the repo root.
#   bash scripts/build.sh          devnet build + the Mollusk test suite
#   bash scripts/build.sh mainnet  the mainnet build only
# The deployed mainnet program is the verifiable (Docker) build:
#   solana-verify build --library-name mutare_program -- --features bpf-entrypoint,mainnet
set -euo pipefail
if [ "${1:-}" = "mainnet" ]; then
  cargo build-sbf --manifest-path program/Cargo.toml --sbf-out-dir target/deploy -- --features "bpf-entrypoint,mainnet"
  sha256sum target/deploy/mutare_program.so; exit 0
fi
OUT=target/deploy-devnet
cargo build-sbf --manifest-path program/Cargo.toml --sbf-out-dir "$OUT" -- --features "bpf-entrypoint,devnet"
cargo build-sbf --manifest-path winternitz/Cargo.toml --sbf-out-dir "$OUT" -- --features "bpf-entrypoint"
# The tests run SPL Token, the ATA program, Metaplex Token Metadata and Memo as they are on mainnet.
F=program/tests/fixtures; mkdir -p "$F"
for pair in spl_token:TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA spl_ata:ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL mpl_token_metadata:metaqbxxUerdq28cj1RbAWkYQm3ybzjb6a8bt518x1s spl_memo:MemoSq4gqABAXKb96qnH8TysNcWxMyWCqXgDLGmfcHr; do
  [ -f "$F/${pair%%:*}.so" ] || solana program dump -u mainnet-beta "${pair##*:}" "$F/${pair%%:*}.so"
done
SBF_OUT_DIR="$PWD/$OUT" cargo test -p mutare-program --features devnet --test mutare -- --test-threads=1
SBF_OUT_DIR="$PWD/$OUT" cargo test -p mutare-winternitz --test winternitz
