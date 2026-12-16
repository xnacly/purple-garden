# Garbage collection

Even thought I designed purple garden specifically to be run without garbage
collection, at some point in a programs execution the available heap is
exhausted and needs to be cleaned up somehow.

There are a list of things the _Bilbao style garbage collector_ (bsgc)
optimises for:

1. being fast
2. being out of the way
3. being simple and optional

To arrive at these goals, the garbage collector is split into three stages:
mark (1), sweep (2) and off (3).

<!-- TODO: document architecture and tradeoffs here -->

## Constraints for bsgc

Purple garden targets to be both embedded and also run as an interpreters
binary, thus it has a unique set of constraints forcing some tradeoffs in the
architecture and its implementation:

- Gc cant be parallel
- ...

<!-- TODO: list the rest here -->
