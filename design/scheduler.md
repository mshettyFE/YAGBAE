# Time 

- Different components need to keep track of time/cycles passed (re Timers, CPU, DMA, PPU etc.) How should this be handled?
    - Should do catch up emulation: Run CPU until an device access happens, then catch up that device to the CPU
    - Problem with this: Timers need to be async from CPU and provide interrupts triggering CPU to stop. Can not do that with thi s design
- Combine CPU catchup with scheduler
    - As a side effect of r/w to a device, can calculate the exact cycle when an event needs to happen and put in priority queue
    - CPU runs ahead until the next event in the scheduler
        - One gotcha is that next event might be invalidated. Cure is to poll scheduler after each instruction happens 
        - Events can be invalidated, so need mechanism to identify and remove items from scheduler
        - keyboard/user input is real time, not cycle time, so need to add those events at a fixed frequency to scheduler
- Scheduler keeps track of absolute number of cycles which have passed

- The simplest way is just to update all of the devices after each CPU instruction elapses, then have a global counter keeping track of the total elapsed time.
    - TBH, this would be good enough at the GBA clock speeds and should be a first pass implementation
