# Bus Design 

Doing this first because all other devices hook into this, so want to nail the API here.

The bus is not memory, it is the routing of signals from different devices to each other.

On the GBA only the  CPU and DMA need full r/w access across large chunks of address space.

Have each device manage its own memory/registers. Provide API to probe these values. Have bus map absolute address onto these APIs. 

There should be a side-effect free API which a debugger can access. Use free functions for each case to make JIT easier to do later.

Trait has free functions for:
    - 8/16/32 bit access 
    - read/write
    - seq/non-seq 
    - internal_cycles: for when the CPU doesnt access memory 
  
