#!/bin/sh
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
source_dir=$(cd "${1:?pass the Dragonfly source directory}" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
go mod init parity.example/df
mkdir -p server/mcrandom server/entity/combat/pocketmine
cp "$source_dir"/server/internal/mcrandom/*.go server/mcrandom/
cp "$source_dir"/server/entity/combat/pocketmine/*.go server/entity/combat/pocketmine/
rust-anything bridge . server/mcrandom/
rust-anything bridge . server/entity/combat/pocketmine/
cp "$root/src/random.rs" rust/mcrandom-rs/src/random.rs
cp "$root/parity/bridge/random.rs" rust/mcrandom-rs/src/port.rs
cp "$root/src/entity/pocketmine/formulas.rs" rust/pocketmine-rs/src/formulas.rs
cp "$root/parity/bridge/combat.rs" rust/pocketmine-rs/src/port.rs
for unit in rust/mcrandom-rs rust/pocketmine-rs; do
    rust-anything record "$unit"
    rust-anything build "$unit"
    rust-anything diff "$unit"
    rust-anything gate "$unit"
done
