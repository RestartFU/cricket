#!/bin/sh
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
source_dir=$(cd "${1:?pass the Dragonfly source directory}" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$source_dir"
for program in oracle smelting consumables drops; do
    go build -o "$work/$program" "$root/parity/$program.go"
done
cd "$work"
./oracle export
./smelting
./consumables > consumables.json
./drops > drops.json
for name in biomes implemented_items smelting fuels consumables; do
    cmp "$name.json" "$root/data/$name.json"
done
for name in traits drops picks collision; do
    gzip -dc "$root/data/$name.json.gz" | cmp "$name.json" -
done
echo 'All nine generated tables match Dragonfly.'
