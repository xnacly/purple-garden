//! Forward register allocator for the backends:
//!
//! - Registers are handed out in a pass before the backend emits code
//! - A value takes a free register (or a slot) at its definition and keeps it for its whole interval
//! - A register returns to the free list once the interval holding it ends or before the current allocation point
//!
//! For instructions clobbering fixed registers (such as helper calls, or x86 `idiv`)  the live
//! values it would clobber must be copied into free registers around the instruction and again
//! copied back.
//!
//! xralloc2 is target-independent by allowing a pool of registers to be defined per
//! [`Class`]: general purpose registers hold integers and pointers, floating point
//! registers hold doubles.
use std::{
    alloc::{Allocator, Global},
    fmt,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Location {
    /// A stack slot, jit indexes via memory offset
    Stack(u16),
    /// A register
    Reg(Reg),
}

impl fmt::Display for Location {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stack(slot) => write!(f, "s{slot}"),
            Self::Reg(reg) => reg.fmt(f),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Gpr,
    Fpr,
}

/// A physical register, numbered within its class' register file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reg {
    Gpr(u8),
    Fpr(u8),
}

impl Reg {
    #[must_use]
    pub fn new(class: Class, num: u8) -> Self {
        match class {
            Class::Gpr => Self::Gpr(num),
            Class::Fpr => Self::Fpr(num),
        }
    }

    #[must_use]
    pub fn class(self) -> Class {
        match self {
            Self::Gpr(_) => Class::Gpr,
            Self::Fpr(_) => Class::Fpr,
        }
    }

    #[must_use]
    pub fn num(self) -> u8 {
        match self {
            Self::Gpr(num) | Self::Fpr(num) => num,
        }
    }
}

/// The backend's register number, `g` for gprs and `f` for fprs: `g3` is `r3` in bc and `rbx`
/// on x86.
impl fmt::Display for Reg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Gpr(num) => write!(f, "g{num}"),
            Self::Fpr(num) => write!(f, "f{num}"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Xralloc2<S: Allocator = Global> {
    map: Vec<Option<Location>, S>,
    /// `(last_use, location)` of every value currently holding a register or slot.
    active: Vec<(u32, Location), S>,
    /// Allocation order per [`Class`], the most preferred register last.
    pool: [Vec<u8, S>; 2],
    /// Bitmask per [`Class`] of the registers currently free.
    free: [u64; 2],
    /// Bitmask per [`Class`] of every register handed out since [`Xralloc2::reset`].
    used: [u64; 2],
    /// Freed slots, reused before a new one is opened.
    free_slots: Vec<u16, S>,
    /// Slots opened since [`Xralloc2::reset`], the frame holds this many.
    slots: u16,
}

impl Default for Xralloc2 {
    fn default() -> Self {
        Self::new_in(Global)
    }
}

impl<S: Allocator + Clone> Xralloc2<S> {
    pub fn new_in(scratch: S) -> Self {
        Self {
            map: Vec::new_in(scratch.clone()),
            active: Vec::new_in(scratch.clone()),
            pool: [Vec::new_in(scratch.clone()), Vec::new_in(scratch.clone())],
            free: [0; 2],
            used: [0; 2],
            free_slots: Vec::new_in(scratch),
            slots: 0,
        }
    }

    pub fn reset(&mut self, ids: usize, gprs: &[u8], fprs: &[u8]) {
        self.map.clear();
        self.map.resize(ids, None);
        self.active.clear();
        for (class, regs) in [gprs, fprs].into_iter().enumerate() {
            self.pool[class].clear();
            self.pool[class].extend_from_slice(regs);
            self.free[class] = regs.iter().fold(0, |mask, &num| mask | 1u64 << num);
        }
        self.used = [0; 2];
        self.free_slots.clear();
        self.slots = 0;
    }

    pub fn location(&self, id: impl Into<usize>) -> Option<Location> {
        self.map.get(id.into()).copied().flatten()
    }

    /// The register of `id`, `None` if it has none or lives in a slot.
    pub fn reg(&self, id: impl Into<usize>) -> Option<Reg> {
        match self.location(id)? {
            Location::Reg(reg) => Some(reg),
            Location::Stack(_) => None,
        }
    }

    /// Slots opened since [`Xralloc2::reset`]
    pub fn slots(&self) -> u16 {
        self.slots
    }

    /// Assign `id` a register of `class`, reusing those of values whose last
    /// use is at or before `at`, or a slot if none is free.
    pub fn alloc(
        &mut self,
        id: impl Into<usize>,
        class: Class,
        at: u32,
        last_use: u32,
    ) -> Location {
        self.alloc_hinted(id, class, at, last_use, None, None)
    }

    /// [`Xralloc2::alloc`], prioritising `hint` if it is free at `at`, and `slot_hint` if no
    /// register is.
    pub fn alloc_hinted(
        &mut self,
        id: impl Into<usize>,
        class: Class,
        at: u32,
        last_use: u32,
        hint: Option<Reg>,
        slot_hint: Option<u16>,
    ) -> Location {
        let id = id.into();
        // A value keeps its location for its whole live interval, so if its marked as used and
        // requested again, its the same location
        if let Some(location) = self.location(id) {
            return location;
        }

        // Values whose last use is at or before `at` are dead, their reg should be free again
        //
        // This is what enables reuse of the reg l is in for d in `d = l + r` (if l dead at at)
        self.expire(at);

        // The pool is ordered, so the preferred register (hint) must be at the back and be popped
        // as the allocated register
        let num = match hint {
            Some(hint) if hint.class() == class && self.try_take(hint).is_some() => {
                Some(hint.num())
            }
            _ => self.pop(class),
        };

        let location = match num {
            Some(num) => {
                let reg = Reg::new(class, num);
                self.mark_used(reg);
                Location::Reg(reg)
            }
            None => Location::Stack(
                slot_hint
                    .and_then(|slot| self.try_take_slot(slot))
                    .unwrap_or_else(|| self.take_slot()),
            ),
        };
        crate::trace!(
            "[xralloc2] %v{id} [{at}, {last_use}] -> {location}{}",
            match hint {
                Some(hint) if Location::Reg(hint) == location => " (hinted)".to_string(),
                Some(hint) => format!(" (hint {hint} taken)"),
                None => String::new(),
            }
        );
        self.active.push((last_use, location));
        self.map[id] = Some(location);
        location
    }

    /// Assign `id` the free register `reg`, where a parameter arrives. `None` if `reg` isn't free.
    pub fn try_alloc_at(&mut self, id: impl Into<usize>, reg: Reg, last_use: u32) -> Option<Reg> {
        self.try_take(reg)?;
        crate::trace!("[xralloc2] param -> {reg}, last use {last_use}");
        self.active.push((last_use, Location::Reg(reg)));
        self.map[id.into()] = Some(Location::Reg(reg));
        Some(reg)
    }

    /// Free the registers and slots of values whose last use is at or before `at`.
    pub fn expire(&mut self, at: u32) {
        let Self {
            active,
            free,
            free_slots,
            ..
        } = self;
        active.retain(|&(end, location)| {
            if end <= at {
                match location {
                    Location::Reg(reg) => free[reg.class() as usize] |= 1u64 << reg.num(),
                    Location::Stack(slot) => free_slots.push(slot),
                }
            }
            end > at
        });
    }

    /// Registers holding values still needed after pos
    pub fn live_after(&self, pos: u32) -> impl Iterator<Item = Reg> + '_ {
        self.active
            .iter()
            .filter(move |&&(end, _)| end > pos)
            .filter_map(|&(_, location)| match location {
                Location::Reg(reg) => Some(reg),
                Location::Stack(_) => None,
            })
    }

    /// Take `reg` off the free list until [`Xralloc2::give_back`]. `None` if it isn't free.
    pub fn try_take(&mut self, reg: Reg) -> Option<Reg> {
        let bit = 1u64 << reg.num();
        let free = &mut self.free[reg.class() as usize];
        if *free & bit == 0 {
            return None;
        }
        *free &= !bit;
        self.mark_used(reg);
        Some(reg)
    }

    pub fn give_back(&mut self, reg: Reg) {
        self.free[reg.class() as usize] |= 1u64 << reg.num();
    }

    /// Take a free slot until [`Xralloc2::give_back_slot`], opening one if none is.
    pub fn take_slot(&mut self) -> u16 {
        self.free_slots.pop().unwrap_or_else(|| {
            self.slots += 1;
            self.slots - 1
        })
    }

    fn try_take_slot(&mut self, slot: u16) -> Option<u16> {
        let at = self.free_slots.iter().position(|&free| free == slot)?;
        Some(self.free_slots.remove(at))
    }

    pub fn give_back_slot(&mut self, slot: u16) {
        self.free_slots.push(slot);
    }

    /// Take the most preferred free register of `class`, be it the last or the newest, etc.
    fn pop(&mut self, class: Class) -> Option<u8> {
        let free = &mut self.free[class as usize];
        let num = self.pool[class as usize]
            .iter()
            .rev()
            .copied()
            .find(|&num| *free & (1u64 << num) != 0)?;
        *free &= !(1u64 << num);
        Some(num)
    }

    pub fn used(&self, reg: Reg) -> bool {
        self.used[reg.class() as usize] & (1u64 << reg.num()) != 0
    }

    fn mark_used(&mut self, reg: Reg) {
        self.used[reg.class() as usize] |= 1u64 << reg.num();
    }
}

#[cfg(test)]
mod tests {
    use super::{Class, Location, Reg, Xralloc2};

    /// A value dying at `at` frees its register for the one defined there,
    /// which is what lets `d = l + r` reuse `l`'s register.
    #[test]
    fn dying_value_hands_its_register_to_the_next_def() {
        let mut ra = Xralloc2::default();
        ra.reset(2, &[1, 0], &[]);
        assert_eq!(
            ra.alloc(0usize, Class::Gpr, 0, 4),
            Location::Reg(Reg::Gpr(0))
        );
        assert_eq!(
            ra.alloc(1usize, Class::Gpr, 4, 6),
            Location::Reg(Reg::Gpr(0))
        );
    }

    /// The classes are separate register files: a double and an integer
    /// never compete for a register, and a dying double only frees an fpr.
    #[test]
    fn classes_are_allocated_independently() {
        let mut ra = Xralloc2::default();
        ra.reset(4, &[0], &[0]);
        assert_eq!(
            ra.alloc(0usize, Class::Gpr, 0, 10),
            Location::Reg(Reg::Gpr(0))
        );
        assert_eq!(
            ra.alloc(1usize, Class::Fpr, 0, 2),
            Location::Reg(Reg::Fpr(0))
        );
        assert_eq!(ra.alloc(2usize, Class::Gpr, 2, 4), Location::Stack(0));
        assert_eq!(
            ra.alloc(3usize, Class::Fpr, 2, 4),
            Location::Reg(Reg::Fpr(0))
        );
        assert!(ra.used(Reg::Gpr(0)));
        assert!(ra.used(Reg::Fpr(0)));
        assert!(!ra.used(Reg::Fpr(1)));
    }

    /// Without a free register a value lives in a slot, which it hands to the next one once it
    /// dies. Only registers count as live across a call.
    #[test]
    fn values_without_a_register_share_slots() {
        let mut ra = Xralloc2::default();
        ra.reset(4, &[0], &[]);
        assert_eq!(
            ra.alloc(0usize, Class::Gpr, 0, 10),
            Location::Reg(Reg::Gpr(0))
        );
        assert_eq!(ra.alloc(1usize, Class::Fpr, 1, 3), Location::Stack(0));
        assert_eq!(ra.alloc(2usize, Class::Gpr, 2, 6), Location::Stack(1));
        assert_eq!(ra.alloc(3usize, Class::Gpr, 3, 6), Location::Stack(0));
        assert_eq!(ra.reg(3usize), None);
        assert_eq!(ra.slots(), 2);
        assert_eq!(ra.live_after(4).collect::<Vec<_>>(), [Reg::Gpr(0)]);
    }
}
