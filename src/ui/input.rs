use super::*;

#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputLock {
    Camera = 2,
    Movement = 4,
    LateralMovement = 16,
    Sneak = 32,
    Jump = 64,
    Mount = 128,
    Dismount = 256,
    Forward = 512,
    Backward = 1024,
    Left = 2048,
    Right = 4096,
}

impl Player {
    pub fn input_locked(&self, input: InputLock) -> bool {
        self.input_locks & input as u32 != 0
    }
    pub fn lock_input(&mut self, input: InputLock) -> Result<()> {
        self.set_input_locks(self.input_locks | input as u32)
    }
    pub fn unlock_input(&mut self, input: InputLock) -> Result<()> {
        self.set_input_locks(self.input_locks & !(input as u32))
    }
    pub fn clear_input_locks(&mut self) -> Result<()> {
        self.set_input_locks(0)
    }
    fn set_input_locks(&mut self, locks: u32) -> Result<()> {
        if self.input_locks != locks {
            self.send(&UpdateClientInputLocks { locks })?;
            self.input_locks = locks;
        }
        Ok(())
    }
}
