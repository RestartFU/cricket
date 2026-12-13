#[path = "random.rs"]
pub mod random;
pub fn mix_stafford13(seed: u64) -> Result<u64, String> {
    Ok(random::mix_stafford13(seed))
}
