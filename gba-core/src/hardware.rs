//! Hardware is flat data of all the non-CPU components of the core, so that they can talk to each
//! properly

mod memory_map;
mod waitstates;
mod scheduler;

use crate::bus::{Bus,Timed,Access};
use scheduler::Scheduler;


#[derive(Default)]
struct Hardware{
    scheduler:Scheduler    
}

impl Bus for Hardware{
    fn read8(&mut self, addr: u32, access: Access) -> Timed<u8>{todo!()}
    fn read16(&mut self, addr: u32, access: Access) -> Timed<u16>{todo!()}
    fn read32(&mut self, addr: u32, access: Access) -> Timed<u32>{todo!()}
    fn write8(&mut self, addr: u32, data: u8, access: Access) -> Timed<()>{todo!()}
    fn write16(&mut self, addr: u32, data: u16, access: Access) -> Timed<()>{todo!()}
    fn write32(&mut self, addr: u32, data: u32, access: Access) -> Timed<()>{todo!()}
    fn internal_cycles(&mut self, cycles: u32){self.scheduler.tick(cycles);}
}
