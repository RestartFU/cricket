#!/bin/sh
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
source_dir=$(cd "${1:?pass the Dragonfly source directory}" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
(cd "$source_dir" && go build -o "$work/oracle" "$root/parity/oracle.go")
cd "$root"
(cd "$source_dir" && go build -o "$work/saves" "$root/parity/saves.go")
CRICKET_SAVES="$work/saves" cargo test --locked --test storage
cargo build --locked --example compare
bin=$(cargo metadata --no-deps --format-version 1 | python3 -c 'import json,sys;print(json.load(sys.stdin)["target_directory"])')/debug/examples/compare
cd "$work"
python3 - <<'PY' > inputs.jsonl
import json
cases = ["palette","creative"]
cases += [f"chunk:{d}:{n}" for d in range(3) for n in (0,1,2,4,8,16,32,64,256,512,4096)]
cases += [f"xp:{n}" for n in (-100,0,1000,2000,4000,8000,16000,32000)]
cases += [f"mining:{n}" for n in range(64)]
cases += ["tool:shears"] + ["tool:"+tier+"_"+tool for tier in ("wooden","stone","golden","copper","iron","diamond","netherite") for tool in ("pickaxe","axe","shovel","hoe","sword")]
for case in cases:
    print(json.dumps(dict(name=case.replace(":","-"),args=[case])))
PY
rust-anything app record . --inputs inputs.jsonl --no-traps -- ./oracle
rust-anything app replay . --build "$bin"
