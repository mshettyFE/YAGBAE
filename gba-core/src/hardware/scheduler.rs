//! Scheduler for when to catch up events
//! TODO: currently just a glorified global counter. Update this once lockstep implementation
//! is in place. Purely software abstraction, but it ties into coordinating all of the hardware.

#[derive(Default)]
pub struct Scheduler{
  pub now: u64 
}

impl Scheduler{
    pub fn tick(&mut self, cycles: u32) { self.now += cycles as u64;}
}
