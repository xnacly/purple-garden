# Garbage collection

Even thought I designed purple garden specifically to be run without garbage
collection, at some point in a programs execution the available heap is
exhausted and needs to be cleaned up somehow.

There are a list of things the _Bilbao style garbage collector_ (bsgc)
optimises for:

1. being fast
2. being out of the way
3. being simple and optional
4. being deterministic and predictable

To arrive at these goals, the garbage collector is split into three stages:
mark (1), sweep (2) and off (3).

## Constraints for bsgc

Purple garden targets to be both embedded and also run as an interpreters
binary, thus it has a unique set of constraints forcing some tradeoffs in the
architecture and its implementation:

- Gc cant be parallel when embedding purple garden
- Gc may be parallel when using purple garden as a standalone binary
- Gc stage transitions must be deterministic and not occur on allocation requests
- Gc probing for state transitions must be explicit and understandable
    - for instance heap exhaustion: off->mark
    - or mark stage finished: mark->sweep
    - or sweep stage finished: sweep->off

## Modeling the garbage collection stage transitions

Since the constraints lay out the requirement for the explict nature of the gc
stage transitioning, I introduce the `probe` instruction, which models the
gc trigger by naming its side effect.

```llvm
%v0:Void = probe 
```

This may feel very unintuitive, since garbage collection stage transitions are
commonly triggered on allocation requests and them exceeding the configured
heap exhaustion limit.

This instruction may include meta data in the future, for instance:

- allocated registers in scope
- allocated stack slots in scope

Prior art does include the LuaJIT GC and the `test_heap` BEAM instruction.

To make this work, the configured heap size is a hint rather than a hard limit,
simply to allow allocations outside of heap max and cleaning up in an non
blocking manner, eventually arriving at the configured max heap size.

### Reducing/Reordering stage transitions

The issue with this design is threefold, first and foremost the placement of
the aforementioned probing instruction, which can either greatly improve the
throughput of a given allocation heavy code section, or heavily reduce it. 

To move the runtime behaviour towards high throughput, reducing the amount of
probes while keeping the allocation and deallocation behaviour safe.

There are a list of optimisations to be tried for this purpose:

- hoisting the probe instruction out of loops 
- eliminiating multiple consecutive probes

    ```llvm
    b0():
        Alloc Array<Byte>
        Probe
        Alloc Array<Byte>
        Probe
        Alloc Array<Byte>
        Probe
    ; =>
    b0():
        Alloc Array<Byte>
        Alloc Array<Byte>
        Alloc Array<Byte>
        Probe
    ```

## Parallelism

Due to purple gardens immutable value design, any value
created after the mark stages start can only point to values
created before said stage. Thus there are no write barriers
necessary and only the roots change.

This enables (at least) concurrent marking :)

## The gc trait

```rust
trait Gc<A = PageAlloc> {
    fn try_alloc(&self) -> Result<NonNull<const *u8>, GcError>
    fn should_collect(&self) -> bool
    fn try_collect(&self) -> Result<(), GcError>
}
```

