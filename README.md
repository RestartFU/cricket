# Cricket

Cricket is a Rust port of [ZenoMCPE/dragonfly](https://github.com/ZenoMCPE/dragonfly) for Minecraft Bedrock. It includes an embeddable server library and a standalone executable. It uses [Rustytunnel](https://github.com/RestartFU/rustytunnel) and [rs-nethernet](https://github.com/RestartFU/rs-nethernet) for NetherNet. The server runs entirely in Rust.

**Status** — In development. The compatibility target is the complete Dragonfly fork at `5328c91632976fd6b58ef6abbdef6b94318669c9`, with RakNet excluded. Full parity is unverified. Keep backups and test with copies of existing worlds.

## Run

Use a current stable Rust toolchain. To run a local, ephemeral server with a custom command and a form, use the [lobby example](examples/lobby.rs).

```sh
cargo run --locked --example lobby
```

It prints the local signaling address, disables authentication and skips saving. Use a NetherNet client to connect.

To run the standalone server with persistence and authentication, use the following command.

```sh
cargo run --locked --release --bin cricket -- config.toml
```

On first launch, Cricket writes the default config. It listens on TCP 19132 for signaling and UDP 19133 for WebRTC. The default world, player database, resource packs and identity key live under `world/`, `players/`, `resources/` and `keys/`. Keep the identity key private. Ctrl+C stops the server and flushes saves.

## Embed

```rust
use cricket::{Config, Handler, Player, Server};

struct Welcome;

impl Handler for Welcome {
    fn join(&mut self, player: &mut Player) {
        player.message("Welcome!");
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let mut server = Server::bind(Config::load("config.toml")?).await?;
    server.set_handler(Welcome);
    server.serve_until(async {
        let _ = tokio::signal::ctrl_c().await;
    }).await
}
```

Use `Server::handle` before starting the event loop to submit work from other tasks. A `PlayerHandle` follows a session across dimensions and expires on disconnect. Use `ServerHandle::call_actor` for non-player actors. Each callback receives the actor’s current world when it runs and fails if the actor has been removed. Callbacks run on the simulation thread, so move slow I/O outside them.

## Compatibility

| Area | Implemented | Known gaps |
| --- | --- | --- |
| Network | NetherNet, login, status, packs, chunk streaming, multiplayer, chat, commands, forms, scoreboards and titles | Some packet handlers and viewer updates, advanced command argument handling and online client coverage |
| World | Block states, biome definitions, network and disk chunks, lighting, time, weather, flat generation, scheduled and random ticks, fluid flow, portals and redstone | Complex block interactions, redstone edges, legacy state conversion and some random ticks |
| Gameplay | Inventory, crafting, workstations, physical containers, writable books, block picking, consumables, effects, mining, combat, pickups, projectiles and mobs | Species-specific behavior, some collisions, fishing, Java combat variants, item interactions and drops |
| Storage | Bedrock LevelDB world columns and actors, level.dat, player data, inventory and Ender Chest | Migration of older worlds and opaque extension data need more fixtures |
| Extensions | Typed session hooks, commands, world tasks, custom registries and native packet access | Parts of the Go event, plugin and provider APIs |

The packet definitions and codecs are maintained in Rustytunnel. Cricket re-exports them as `cricket::protocol`. Natural spawning is opt-in through `server.actors.natural_spawner`.

## Verification

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
```

The integration suite connects local NetherNet clients and exercises the server. Run the separate comparison harness with Go, Python 3, Rust Anything and a checkout of the pinned Dragonfly source with working Go dependencies.

```sh
sh parity/check.sh /path/to/dragonfly
sh parity/units.sh /path/to/dragonfly
sh parity/tables.sh /path/to/dragonfly
```

The first harness compares registry hashes, creative entries, encoded chunks, mining times and experience against the Go implementation. It also opens a Rust save in Dragonfly, modifies the column and player there, and reads both back in Rust. The second copies two Go packages into a temporary module to run Rust Anything unit checks against the Rust combat and random number functions. The last regenerates and checks nine data tables, including block collision boxes, block picks, drops, fuel and consumables. These checks cover specific behaviors. They do not establish whole-server parity.

## License

[MIT](LICENSE). The port, built-in registry data and pack assets derive from Dragonfly. The Go files under `parity/` are reference tools and are never compiled into the server.
