pub const fn mix_stafford13(seed: u64) -> u64 {
    let x = (seed ^ (seed >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    let x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
    x ^ (x >> 31)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Xoroshiro128PlusPlus(u64, u64);

impl Xoroshiro128PlusPlus {
    pub const fn new(first: u64, second: u64) -> Self {
        Self(first, second)
    }
    pub fn next_u64(&mut self) -> u64 {
        let result = self
            .0
            .wrapping_add(self.1)
            .rotate_left(17)
            .wrapping_add(self.0);
        let mixed = self.1 ^ self.0;
        self.0 = self.0.rotate_left(49) ^ mixed ^ (mixed << 21);
        self.1 = mixed.rotate_left(28);
        result
    }
}

#[test]
fn wrapping_vectors() {
    assert_eq!(mix_stafford13(0), 0);
    assert_eq!(mix_stafford13(1), 0x5692161d100b05e5);
    let mut rng = Xoroshiro128PlusPlus::new(1, 2);
    assert_eq!(rng.next_u64(), 393217);
    assert_eq!(Xoroshiro128PlusPlus::new(u64::MAX, 1).next_u64(), u64::MAX);
}
