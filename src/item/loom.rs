use super::{
    Workstation,
    request::{Slot, Transaction},
};
use anyhow::{Context, Result, bail, ensure};
use rustytunnel::{
    nbt::{Compound, Value},
    protocol::constants::*,
};

fn required_pattern(id: &str) -> Result<Option<&'static str>> {
    let pattern = match id {
        "bri" => "field_masoned",
        "cre" => "creeper",
        "cbo" => "bordure_indented",
        "flo" => "flower",
        "moj" => "mojang",
        "sku" => "skull",
        "glb" => "globe",
        "pig" => "piglin",
        "flw" => "flow",
        "gus" => "guster",
        "bo" | "mc" | "cr" | "lud" | "rd" | "ld" | "rud" | "gra" | "gru" | "hh" | "hhb" | "vh"
        | "vhr" | "mr" | "ss" | "bl" | "br" | "tl" | "tr" | "sc" | "bs" | "cs" | "dls" | "drs"
        | "ls" | "ms" | "rs" | "ts" | "bt" | "tt" | "bts" | "tts" => return Ok(None),
        _ => bail!("unknown loom pattern"),
    };
    Ok(Some(pattern))
}

impl Transaction<'_> {
    pub(super) fn loom(&mut self, pattern: &str, count: u16) -> Result<()> {
        ensure!(
            self.player.workstation == Workstation::Loom && count > 0,
            "invalid loom operation"
        );
        let banner_slot = Slot::new(CONTAINER_LOOM_INPUT, 9);
        let dye_slot = Slot::new(CONTAINER_LOOM_DYE, 10);
        let mut banner = self.read(banner_slot)?.clone();
        let mut dye = self.read(dye_slot)?.clone();
        ensure!(
            banner.count() >= count && dye.count() >= count,
            "insufficient loom input"
        );
        ensure!(
            banner.vanilla_key() == "banner"
                && !matches!(banner.nbt().get("Type"), Some(Value::Int(1))),
            "invalid banner"
        );
        if let Some(required) = required_pattern(pattern)? {
            let item = self.read(Slot::new(CONTAINER_LOOM_MATERIAL, 11))?;
            ensure!(
                item.vanilla_key().strip_suffix("_banner_pattern") == Some(required),
                "wrong banner pattern"
            );
        }
        let color = dye
            .vanilla_key()
            .strip_suffix("_dye")
            .context("invalid dye")?;
        let id = [
            "black",
            "red",
            "green",
            "brown",
            "blue",
            "purple",
            "cyan",
            "light_gray",
            "gray",
            "pink",
            "lime",
            "yellow",
            "light_blue",
            "magenta",
            "orange",
            "white",
        ]
        .iter()
        .position(|&c| c == color)
        .context("invalid dye colour")?;
        let mut result = banner.with_count(count);
        let data = &mut result.item.nbt_data;
        data.insert("id".into(), Value::String("Banner".into()));
        data.insert("Type".into(), Value::Int(0));
        data.insert("Base".into(), Value::Int(banner.metadata() as i32));
        let Value::List(patterns) = data
            .entry("Patterns".into())
            .or_insert_with(|| Value::List(vec![]))
        else {
            bail!("malformed banner patterns")
        };
        patterns.push(Value::Compound(Compound::from([
            ("Pattern".into(), Value::String(pattern.to_owned())),
            ("Color".into(), Value::Int(id as i32)),
        ])));
        banner.decrement(count);
        dye.decrement(count);
        self.set(banner_slot, banner)?;
        self.set(dye_slot, dye)?;
        self.produce(vec![result])
    }
}
