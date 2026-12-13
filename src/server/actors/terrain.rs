use super::*;
pub(super) fn loaded_block(level: &Level, p: BlockPos) -> Option<u32> {
    level.get_chunk(chunk_pos(p)).map(|c| c.block(p, 0))
}
pub(super) fn block_name(level: &Level, p: BlockPos) -> Option<&str> {
    let name = level.registry.state(loaded_block(level, p)?)?.name.as_str();
    Some(name.strip_prefix("minecraft:").unwrap_or(name))
}
impl Terrain for Level {
    fn solid(&self, p: BlockPos) -> bool {
        if !self.dimension.contains_y(p[1]) {
            return false;
        }
        let Some(id) = loaded_block(self, p) else {
            return true;
        };
        if id == self.registry.air() || self.blocks.get(id).is_some_and(|b| b.liquid) {
            return false;
        }
        !matches!(
            block_name(self, p),
            Some(
                "fire"
                    | "soul_fire"
                    | "tallgrass"
                    | "short_grass"
                    | "torch"
                    | "redstone_wire"
                    | "ladder"
                    | "vine"
                    | "portal"
                    | "end_portal"
                    | "air"
                    | "cave_air"
                    | "void_air"
            )
        )
    }
    fn liquid(&self, p: BlockPos) -> bool {
        self.get_chunk(chunk_pos(p)).is_some_and(|c| {
            (0..=1).any(|layer| self.blocks.get(c.block(p, layer)).is_some_and(|b| b.liquid))
        })
    }
    fn friction(&self, p: BlockPos) -> f64 {
        match block_name(self, p) {
            Some("ice" | "packed_ice" | "frosted_ice") => 0.98,
            Some("blue_ice") => 0.989,
            Some("slime") => 0.8,
            _ => 0.6,
        }
    }
    fn hazardous(&self, p: BlockPos, fire_immune: bool) -> bool {
        match block_name(self, p) {
            Some(
                "lava" | "flowing_lava" | "fire" | "soul_fire" | "magma" | "campfire"
                | "soul_campfire",
            ) => !fire_immune,
            Some("cactus" | "sweet_berry_bush" | "wither_rose") => true,
            _ => false,
        }
    }
}
