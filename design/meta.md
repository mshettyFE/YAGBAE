# Broader Design Decisions 

## GBA Core Struct 

Top level GBA core is:

struct GBA{
    CPU,
    Hardware
}

where Hardware is a flat struct of structs of all the devices in the console.

This setup satisfies the borrow checker better. CPU is seperate from Hardware b/c it is the main master of the bus.
DMA is the other master, but to better mimic the latching copy behavior, it is inside Hardware. 

