//! Scheduler for when to catch up events
//! TODO: currently just a glorified global counter. Update this once lockstep implementation is in
//! place

#[derive(Default)]
pub struct Scheduler{
  pub now: u64 
}
