use std::alloc::Allocator;

use crate::ir::Scratch;
use purple_garden_allocators::bump::Arena;
use purple_garden_ir::{self as ir, Instr, TypeId, constant::Const};

/// Constant-fold pure syscalls whose arguments are all compile-time constants.
///
/// This pass is intentionally scaffolded around the eligibility analysis first:
/// `Instr::Sys` now carries the resolved function definition, so all data needed
/// to decide whether a syscall *can* fold is local to the IR.
pub fn const_fold_syscalls<'f, F: Arena + Clone + 'f, S: Allocator>(
    fun: &mut ir::Func<'f, F>,
    scratch: &mut Scratch<'_, S>,
) {
    // a folded string lives in the IR's arena, so the IR owns no strings and needs no drop
    let ir = fun.blocks.allocator().clone();
    let alloc_str = |s: &str| -> &'f str {
        let mut bytes = Vec::with_capacity_in(s.len(), ir.clone());
        bytes.extend_from_slice(s.as_bytes());
        std::str::from_utf8(bytes.leak()).expect("copied from a str")
    };

    for bi in 0..fun.blocks.len() {
        if fun.blocks[bi].tombstone {
            continue;
        }

        scratch.reset();

        for ii in 0..fun.blocks[bi].instructions.len() {
            let (previous, current) = fun.blocks[bi].instructions.split_at_mut(ii);
            let instr = &mut current[0];

            if let Instr::LoadConst {
                dst: TypeId { id, .. },
                ..
            } = instr
            {
                scratch.record_const(*id, bi as u32, ii as u32);
            }

            let candidate = syscall_fold_candidate(instr, &fun.params_pool, scratch, previous);
            let Some(candidate) = candidate else {
                continue;
            };

            let Some(value) = (candidate.eval)(&candidate.args, &alloc_str) else {
                continue;
            };

            purple_garden_shared::trace!(
                "[opt::ir::const_fold_syscalls] folded syscall into constant {:?}",
                value
            );

            let dst_id = candidate.dst.id;
            *instr = Instr::LoadConst {
                dst: candidate.dst,
                value,
                span: candidate.span,
            };
            scratch.record_const(dst_id, bi as u32, ii as u32);
        }
    }
}

#[derive(Debug)]
struct SyscallFoldCandidate<'ir, A: Allocator> {
    dst: TypeId<'ir>,
    eval: ir::ConstEvalFn,
    args: Vec<Const<'ir>, A>,
    span: u32,
}

fn syscall_fold_candidate<'ir, 's, P: Allocator, S: Allocator>(
    instr: &Instr<'ir>,
    params: &ir::Pool<ir::Id, P>,
    scratch: &Scratch<'s, S>,
    previous: &[Instr<'ir>],
) -> Option<SyscallFoldCandidate<'ir, &'s S>> {
    let Instr::Sys {
        dst,
        fun,
        args,
        span,
        ..
    } = instr
    else {
        return None;
    };

    if !fun.pure {
        return None;
    }

    let eval = fun.eval?;

    let args = super::try_collect_in(
        params.get(args.0).iter().map(|arg| {
            scratch
                .const_def(*arg)
                .and_then(|def| const_value(previous, def).cloned())
        }),
        scratch.alloc(),
    )?;

    Some(SyscallFoldCandidate {
        dst: dst.clone(),
        eval,
        args,
        span: *span,
    })
}

fn const_value<'instr, 'ir>(
    instructions: &'instr [Instr<'ir>],
    def: crate::ir::ConstDef,
) -> Option<&'instr Const<'ir>> {
    let Instr::LoadConst { value, .. } = instructions.get(def.instr as usize)? else {
        return None;
    };
    Some(value)
}

#[cfg(test)]
mod tests {
    use super::syscall_fold_candidate;
    use crate::ir::Scratch;
    use crate::ir::dce;
    use purple_garden_allocators::bump::BumpAlloc;
    use purple_garden_ir::{
        Block, EMPTY_PARAMS, Func, Id, Instr, TypeId, constant::Const, ptype::Type,
    };
    use purple_garden_shared::BuiltinFn;
    use std::ffi::c_void;

    unsafe extern "C" fn test_syscall(_: *mut c_void) {}

    fn double_int<'c>(args: &[Const<'c>], _: &dyn Fn(&str) -> &'c str) -> Option<Const<'c>> {
        let Const::Int(value) = args.first()? else {
            return None;
        };
        Some(Const::Int(value * 2))
    }

    static PURE_FN: purple_garden_ir::Fn<'static> = purple_garden_ir::Fn {
        name: "pure",
        doc: "",
        ptr: test_syscall as BuiltinFn,
        pure: true,
        eval: Some(double_int),
        arg_names: &["arg"],
        args: &[Type::Int],
        ret: Type::Int,
        specialises: None,
        with_slots: false,
        intrinsic: None,
        native: None,
    };

    static IMPURE_FN: purple_garden_ir::Fn<'static> = purple_garden_ir::Fn {
        name: "impure",
        doc: "",
        ptr: test_syscall as BuiltinFn,
        pure: false,
        eval: None,
        arg_names: &["arg"],
        args: &[Type::Int],
        ret: Type::Int,
        specialises: None,
        with_slots: false,
        intrinsic: None,
        native: None,
    };

    #[test]
    fn candidate_requires_pure_syscall_with_const_args() {
        let mut params = purple_garden_ir::Pool::default();
        let args = purple_garden_ir::ParamsId(params.intern([Id(0)]));
        let mut scratch = Scratch::default();
        scratch.record_const(Id(0), 0, 0);
        let previous = vec![Instr::LoadConst {
            dst: TypeId {
                id: Id(0),
                ty: Type::Int,
            },
            value: Const::Int(7),
            span: 0,
        }];

        let instr = Instr::Sys {
            dst: TypeId {
                id: Id(1),
                ty: Type::Int,
            },
            path: "testing",
            fun: &PURE_FN,
            args,
            span: 12,
        };

        let candidate =
            syscall_fold_candidate(&instr, &params, &scratch, &previous).expect("fold candidate");
        assert_eq!(candidate.args, vec![Const::Int(7)]);
        assert_eq!(candidate.dst.id, Id(1));
        assert_eq!(
            (candidate.eval)(&candidate.args, &|_| unreachable!()),
            Some(Const::Int(14))
        );
        assert_eq!(candidate.span, 12);
    }

    #[test]
    fn candidate_rejects_impure_or_non_const_args() {
        let mut params = purple_garden_ir::Pool::default();
        let no_args = purple_garden_ir::ParamsId(params.intern([]));
        let one_arg = purple_garden_ir::ParamsId(params.intern([Id(0)]));
        let scratch = Scratch::default();

        let impure = Instr::Sys {
            dst: TypeId {
                id: Id(1),
                ty: Type::Int,
            },
            path: "testing",
            fun: &IMPURE_FN,
            args: no_args,
            span: 0,
        };
        assert!(syscall_fold_candidate(&impure, &params, &scratch, &[]).is_none());

        let non_const = Instr::Sys {
            dst: TypeId {
                id: Id(1),
                ty: Type::Int,
            },
            path: "testing",
            fun: &PURE_FN,
            args: one_arg,
            span: 0,
        };
        assert!(syscall_fold_candidate(&non_const, &params, &scratch, &[]).is_none());
    }

    #[test]
    fn impure_syscalls_stay_in_place() {
        let arena: &BumpAlloc = Box::leak(Box::new(BumpAlloc::new()));
        let mut fun = Func::new_in("entry", Id(0), [], Some(Type::Int), arena);
        let args0 = fun.intern_params([Id(0)]);
        let block = Id(0);
        fun.blocks.push(Block {
            tombstone: false,
            id: block,
            instructions: Vec::new_in(arena),
            params: EMPTY_PARAMS,
            term: None,
        });
        fun.blocks[block.0 as usize]
            .instructions
            .push(Instr::LoadConst {
                dst: TypeId {
                    id: Id(0),
                    ty: Type::Int,
                },
                value: Const::Int(7),
                span: 0,
            });
        fun.blocks[block.0 as usize].instructions.push(Instr::Sys {
            dst: TypeId {
                id: Id(1),
                ty: Type::Int,
            },
            path: "testing",
            fun: &IMPURE_FN,
            args: args0,
            span: 0,
        });

        super::const_fold_syscalls(&mut fun, &mut Scratch::default());

        assert!(matches!(
            fun.blocks[block.0 as usize].instructions[1],
            Instr::Sys { .. }
        ));
    }

    #[test]
    fn folds_pure_syscalls_with_const_args() {
        let arena: &BumpAlloc = Box::leak(Box::new(BumpAlloc::new()));
        let mut fun = Func::new_in("entry", Id(0), [], Some(Type::Int), arena);
        let args0 = fun.intern_params([Id(0)]);
        let block = Id(0);
        fun.blocks.push(Block {
            tombstone: false,
            id: block,
            instructions: Vec::new_in(arena),
            params: EMPTY_PARAMS,
            term: None,
        });

        fun.blocks[block.0 as usize]
            .instructions
            .push(Instr::LoadConst {
                dst: TypeId {
                    id: Id(0),
                    ty: Type::Int,
                },
                value: Const::Int(7),
                span: 0,
            });

        fun.blocks[block.0 as usize].instructions.push(Instr::Sys {
            dst: TypeId {
                id: Id(1),
                ty: Type::Int,
            },
            path: "testing",
            fun: &PURE_FN,
            args: args0,
            span: 0,
        });
        fun.blocks[block.0 as usize].term = Some(purple_garden_ir::Terminator::Return {
            value: Some(Id(1)),
            span: 0,
        });

        super::const_fold_syscalls(&mut fun, &mut Scratch::default());

        assert!(matches!(
            fun.blocks[block.0 as usize].instructions[1],
            Instr::LoadConst {
                value: Const::Int(14),
                ..
            }
        ));
    }

    #[test]
    fn dce_removes_dead_const_inputs_after_syscall_fold() {
        fn strlen_eval<'c>(args: &[Const<'c>], _: &dyn Fn(&str) -> &'c str) -> Option<Const<'c>> {
            let Const::Str(s) = args.first()? else {
                return None;
            };
            Some(Const::Int(s.len() as i64))
        }

        static LEN_FN: purple_garden_ir::Fn<'static> = purple_garden_ir::Fn {
            name: "len",
            doc: "",
            ptr: test_syscall as BuiltinFn,
            pure: true,
            eval: Some(strlen_eval),
            arg_names: &["s"],
            args: &[Type::Str],
            ret: Type::Int,
            specialises: None,
            with_slots: false,
            intrinsic: None,
            native: None,
        };

        let arena: &BumpAlloc = Box::leak(Box::new(BumpAlloc::new()));
        let mut fun = Func::new_in("entry", Id(0), [], Some(Type::Int), arena);
        let args0 = fun.intern_params([Id(0)]);
        let block = Id(0);
        fun.blocks.push(Block {
            tombstone: false,
            id: block,
            instructions: Vec::new_in(arena),
            params: EMPTY_PARAMS,
            term: None,
        });

        fun.blocks[block.0 as usize]
            .instructions
            .push(Instr::LoadConst {
                dst: TypeId {
                    id: Id(0),
                    ty: Type::Str,
                },
                value: Const::from("hello world"),
                span: 0,
            });
        fun.blocks[block.0 as usize].instructions.push(Instr::Sys {
            dst: TypeId {
                id: Id(1),
                ty: Type::Int,
            },
            path: "testing",
            fun: &LEN_FN,
            args: args0,
            span: 0,
        });
        fun.blocks[block.0 as usize].term = Some(purple_garden_ir::Terminator::Return {
            value: Some(Id(1)),
            span: 0,
        });

        let mut scratch = Scratch::default();
        super::const_fold_syscalls(&mut fun, &mut scratch);
        dce(&mut fun, &mut scratch);

        assert!(matches!(
            fun.blocks[block.0 as usize].instructions[0],
            Instr::Noop
        ));
        assert!(matches!(
            fun.blocks[block.0 as usize].instructions[1],
            Instr::LoadConst {
                value: Const::Int(11),
                ..
            }
        ));
    }

    #[test]
    fn folds_cascading_pure_syscalls_in_one_pass() {
        fn repeat_eval<'c>(
            args: &[Const<'c>],
            alloc_str: &dyn Fn(&str) -> &'c str,
        ) -> Option<Const<'c>> {
            let [Const::Str(s), Const::Int(n)] = args else {
                return None;
            };
            Some(Const::Str(alloc_str(&s.repeat(*n as usize))))
        }

        static REPEAT_FN: purple_garden_ir::Fn<'static> = purple_garden_ir::Fn {
            name: "repeat",
            doc: "",
            ptr: test_syscall as BuiltinFn,
            pure: true,
            eval: Some(repeat_eval),
            arg_names: &["s", "n"],
            args: &[Type::Str, Type::Int],
            ret: Type::Str,
            specialises: None,
            with_slots: false,
            intrinsic: None,
            native: None,
        };

        let arena: &BumpAlloc = Box::leak(Box::new(BumpAlloc::new()));
        let mut fun = Func::new_in("entry", Id(0), [], Some(Type::Str), arena);
        let args0 = fun.intern_params([Id(0), Id(1)]);
        let args1 = fun.intern_params([Id(3), Id(2)]);
        let block = Id(0);
        fun.blocks.push(Block {
            tombstone: false,
            id: block,
            instructions: Vec::new_in(arena),
            params: EMPTY_PARAMS,
            term: None,
        });

        fun.blocks[block.0 as usize]
            .instructions
            .push(Instr::LoadConst {
                dst: TypeId {
                    id: Id(0),
                    ty: Type::Str,
                },
                value: Const::from("a"),
                span: 0,
            });
        fun.blocks[block.0 as usize]
            .instructions
            .push(Instr::LoadConst {
                dst: TypeId {
                    id: Id(1),
                    ty: Type::Int,
                },
                value: Const::Int(2),
                span: 0,
            });
        fun.blocks[block.0 as usize]
            .instructions
            .push(Instr::LoadConst {
                dst: TypeId {
                    id: Id(2),
                    ty: Type::Int,
                },
                value: Const::Int(3),
                span: 0,
            });
        fun.blocks[block.0 as usize].instructions.push(Instr::Sys {
            dst: TypeId {
                id: Id(3),
                ty: Type::Str,
            },
            path: "testing",
            fun: &REPEAT_FN,
            args: args0,
            span: 0,
        });
        fun.blocks[block.0 as usize].instructions.push(Instr::Sys {
            dst: TypeId {
                id: Id(4),
                ty: Type::Str,
            },
            path: "testing",
            fun: &REPEAT_FN,
            args: args1,
            span: 0,
        });
        fun.blocks[block.0 as usize].term = Some(purple_garden_ir::Terminator::Return {
            value: Some(Id(4)),
            span: 0,
        });

        super::const_fold_syscalls(&mut fun, &mut Scratch::default());

        assert!(matches!(
            fun.blocks[block.0 as usize].instructions[3],
            Instr::LoadConst {
                value: Const::Str("aa"),
                ..
            }
        ));
        assert!(matches!(
            fun.blocks[block.0 as usize].instructions[4],
            Instr::LoadConst {
                value: Const::Str("aaaaaa"),
                ..
            }
        ));
    }
}
