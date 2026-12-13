#[path = "formulas.rs"]
pub mod formulas;
pub fn assess_damage(
    base: f64,
    total: f64,
    previous_base: f64,
    immune: bool,
    has_previous: bool,
) -> Result<serde_json::Value, String> {
    let r = formulas::assess_damage(base, total, has_previous.then_some(previous_base), immune);
    Ok(
        serde_json::json!({"Damage":super::out_num(r.damage),"PreviousModifier":super::out_num(r.previous_modifier),"Accepted":r.accepted,"Cold":r.cold}),
    )
}
pub fn protection_factor(level: i64, type_modifier: f64) -> Result<i64, String> {
    Ok(formulas::protection_factor(level, type_modifier))
}
pub fn melee_damage(
    base: f64,
    strength_level: i64,
    weakness_level: i64,
    sharpness_level: i64,
    critical: bool,
) -> Result<f64, String> {
    Ok(formulas::melee_damage(
        base,
        strength_level,
        weakness_level,
        sharpness_level,
        critical,
    ))
}
pub fn armour_wear(base: f64) -> Result<i64, String> {
    Ok(formulas::armour_wear(base))
}
pub fn thorns_piece(
    level: i64,
    activation_roll: i64,
    damage_roll: i64,
) -> Result<serde_json::Value, String> {
    Ok(serde_json::json!(formulas::thorns_piece(
        level,
        activation_roll,
        damage_roll
    )))
}
pub fn helmet_wear(final_damage: f64, roll: f64) -> Result<i64, String> {
    Ok(formulas::helmet_wear(final_damage, roll))
}
pub fn fire_ticks(
    seconds: i64,
    highest_fire_protection_level: i64,
    existing_ticks: i64,
) -> Result<i64, String> {
    Ok(formulas::fire_ticks(
        seconds,
        highest_fire_protection_level,
        existing_ticks,
    ))
}
pub fn explosion_force(force: f64, highest_blast_protection_level: i64) -> Result<f64, String> {
    Ok(formulas::explosion_force(
        force,
        highest_blast_protection_level,
    ))
}
