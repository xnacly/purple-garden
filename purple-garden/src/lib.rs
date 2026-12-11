// The public API returns diagnostics by value so callers can handle them
// without an additional allocation at every compiler stage.
#![allow(clippy::result_large_err)]

#[cfg(not(all(
    any(target_os = "linux", target_os = "macos"),
    any(target_arch = "x86_64", target_arch = "aarch64")
)))]
compile_error!("purple-garden currently supports only Linux or macOS on x86_64 or aarch64");

use std::{alloc::Allocator, cell::RefCell, collections::HashMap, marker::PhantomData};

use purple_garden_allocators::{
    bump::{Arena, BumpAlloc},
    page::PageAlloc,
};
use purple_garden_bc::{self as bc, CcCallTarget};
use purple_garden_frontend::{
    diagnostic::{Diagnostic, Span},
    lex, lower, parser,
};
pub use purple_garden_runtime::CallArgs;
use purple_garden_runtime::{Anomaly, BuiltinFn, Value};
pub use purple_garden_shared::config;
use purple_garden_shared::trace;
use purple_garden_std::PgType;
use purple_garden_typecheck::{FunctionType, Typechecker};

pub use purple_garden_macros::{GardenOpaque, GardenValue, pg_fn, pg_pkg};

/// Types and traits used when embedding Rust values and packages.
///
/// Most applications only need [`Pg`], the derive macros, and `#[pg_pkg]`.
/// Import this module when implementing an unsafe package function or manual
/// value conversion.
pub mod embed {
    pub use purple_garden_runtime::{
        Anomaly, Field, Fn, FromVm, IntoVm, Intrinsic, NativeFn, PgType, Pkg, Slot, Type, Value,
        Vm, VmConfig,
    };

    #[doc(hidden)]
    pub use purple_garden_runtime::{
        alloc_record, copy_record, decode_record_field, encode_record_field,
    };
}

use embed::{FromVm, Pkg, Vm, VmConfig};

type CodeArena = purple_garden_jit::CodeArena;

/// Configures and compiles a Purple Garden program.
///
/// Start with [`Pg::new`], add the packages the source is allowed to import,
/// and finish with [`Pg::compile`]. The resulting [`Program`] owns its VM and
/// can be run repeatedly.
///
/// # Examples
///
/// ```
/// use purple_garden::Pg;
///
/// let mut program = Pg::new().compile(br#"40 + 2"#)?;
/// assert_eq!(program.run_take::<i64>()?, 42);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug)]
pub struct Pg<'pg, A: Allocator + Clone = PageAlloc> {
    config: config::Config,
    libs: Vec<&'pg Pkg>,
    stdlib: bool,
    unsafe_stdlib: bool,
    alloc: A,
}

impl<'pg> Pg<'pg> {
    /// Creates a compiler configuration with no standard-library packages.
    ///
    /// Use [`Pg::with_stdlib`] to enable the safe standard library, and add
    /// application packages with [`Pg::with_lib`].
    ///
    /// # Examples
    ///
    /// ```
    /// use purple_garden::Pg;
    ///
    /// let program = Pg::new().compile(br#"1"#)?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn new() -> Self {
        Self {
            config: config::Config::default(),
            libs: Vec::new(),
            stdlib: false,
            unsafe_stdlib: false,
            alloc: PageAlloc {},
        }
    }
}

impl<'pg, A: Allocator + Clone> Pg<'pg, A> {
    /// Allocates every compiler stage and the resulting program with
    /// `alloc` instead of [`PageAlloc`].
    ///
    /// # Examples
    ///
    /// ```
    /// use purple_garden::Pg;
    /// use std::alloc::System;
    ///
    /// let mut program = Pg::new().with_alloc(System).compile(br#"40 + 2"#)?;
    /// assert_eq!(program.run_take::<i64>()?, 42);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn with_alloc<B: Allocator + Clone>(self, alloc: B) -> Pg<'pg, B> {
        Pg {
            config: self.config,
            libs: self.libs,
            stdlib: self.stdlib,
            unsafe_stdlib: self.unsafe_stdlib,
            alloc,
        }
    }

    /// Uses `config` for optimisation, JIT, garbage-collection, and
    /// backtrace settings.
    ///
    /// # Examples
    ///
    /// Disable JIT compilation when deterministic bytecode-only execution is
    /// useful for debugging or benchmarking:
    ///
    /// ```
    /// use purple_garden::{Pg, config};
    ///
    /// let mut config = config::Config::default();
    /// config.no_jit = true;
    /// let program = Pg::new().config(config).compile(br#"1"#)?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn config(mut self, config: config::Config) -> Self {
        self.config = config;
        self
    }

    /// Enables the safe standard-library packages for this compilation.
    ///
    /// This makes packages such as `math`, `str`, `io`, and `testing`
    /// available to `import` statements in the source.
    ///
    /// # Examples
    ///
    /// ```
    /// use purple_garden::Pg;
    ///
    /// let mut program = Pg::new()
    ///     .with_stdlib()
    ///     .compile(br#"import "math"
    /// math.abs(-42)"#)?;
    /// assert_eq!(program.run_take::<i64>()?, 42);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn with_stdlib(mut self) -> Self {
        self.stdlib = true;
        self
    }

    /// Enables the unsafe standard-library packages in addition to the safe
    /// standard library.
    ///
    /// This is required for source that imports `unsafe` packages, which can
    /// expose runtime allocation data and platform syscalls. Only enable it
    /// for scripts you trust.
    ///
    /// # Examples
    ///
    /// ```
    /// use purple_garden::Pg;
    ///
    /// let program = Pg::new()
    ///     .with_stdlib()
    ///     .with_unsafe_stdlib()
    ///     .compile(br#"import "unsafe/runtime"
    /// runtime.used()"#)?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn with_unsafe_stdlib(mut self) -> Self {
        self.unsafe_stdlib = true;
        self
    }

    /// Registers an embedded Rust package for this compilation.
    ///
    /// The package can then be imported by its package name in Garden source.
    /// Use [`pg_pkg`] to create package metadata from an ordinary Rust module.
    ///
    /// # Examples
    ///
    /// ```
    /// use purple_garden::{Pg, pg_pkg};
    ///
    /// #[pg_pkg]
    /// mod numbers {
    ///     pub fn twice(value: i64) -> i64 {
    ///         value * 2
    ///     }
    /// }
    ///
    /// let mut program = Pg::new()
    ///     .with_lib(&numbers::PACKAGE)
    ///     .compile(br#"import "numbers"
    /// numbers.twice(21)"#)?;
    /// assert_eq!(program.run_take::<i64>()?, 42);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn with_lib(mut self, lib: &'pg Pkg) -> Self {
        self.libs.push(lib);
        self
    }

    /// Parses, type-checks, optimises, and compiles `input` into a program.
    ///
    /// The first parser, type-checker, lowering, or backend diagnostic is
    /// returned as an error. Package availability is fixed by the builder
    /// configuration used to create this [`Pg`].
    ///
    /// # Examples
    ///
    /// ```
    /// use purple_garden::Pg;
    ///
    /// let mut program = Pg::new().compile(br#"6 * 7"#)?;
    /// assert_eq!(program.run_take::<i64>()?, 42);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn compile(&self, input: &'pg [u8]) -> Result<Program<'pg>, Diagnostic>
    where
        A: 'pg,
    {
        compile(
            &self.config,
            input,
            &self.libs,
            self.stdlib,
            self.unsafe_stdlib,
            self.alloc.clone(),
        )
    }
}

impl Default for Pg<'_> {
    fn default() -> Self {
        Self::new()
    }
}

/// A compiled Purple Garden program.
///
/// A program owns the VM, its bytecode, globals, native JIT pages, and
/// embedded syscall table. Reusing one `Program` preserves its VM allocations
/// while every [`Program::run`] starts a fresh top-level invocation.
///
/// # Examples
///
/// ```
/// use purple_garden::Pg;
///
/// let mut program = Pg::new().compile(br#"40 + 2"#)?;
/// assert_eq!(program.run_take::<i64>()?, 42);
/// assert_eq!(program.run_take::<i64>()?, 42);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug)]
pub struct Program<'p> {
    vm: RefCell<Vm<'p>>,
    entry: usize,
    entry_native: Option<BuiltinFn>,
    syscalls: Vec<BuiltinFn>,
    /// Keeps the native functions referenced by `syscalls` mapped.
    jit: Option<CodeArena>,
    funcs: HashMap<&'p str, (CcCallTarget, FunctionType<'p>)>,
    /// Owns the names and types in `funcs`, declared after it so it is dropped last.
    signatures: BumpAlloc,
}

/// A typed handle to a purple garden function extracted from [`Program`] via
/// [`Program::function`].
///
/// `Args` and `Ret` are the Rust types expected when invoking this function, checked against the
/// Garden declaration when the handle is extracted. The handle borrows its program, so it can
/// neither outlive it nor be invoked on another one:
///
/// ```compile_fail,E0597
/// use purple_garden::Pg;
///
/// let double = {
///     let program = Pg::new().compile(br#"fn double(value: Int) Int { value * 2 }"#).unwrap();
///     program.function::<i64, i64>("double").unwrap()
/// };
/// double.call(21);
/// ```
#[derive(Debug)]
pub struct Function<'f, 'p, Args, Ret> {
    program: &'f Program<'p>,
    target: CcCallTarget,
    types: PhantomData<fn(Args) -> Ret>,
}

/// Error returned by [`Program::function`].
///
/// Signature variants describe a mismatch between the Rust types selected on
/// [`Program::function`] and the Garden function declaration.
#[derive(Debug)]
pub enum CallError {
    /// The compiled source does not define a function with this name.
    Undefined { name: String },
    /// The requested Rust return type does not match the Garden return type.
    ReturnType { expected: String, actual: String },
    /// The requested Rust argument count does not match the Garden declaration.
    ArgumentCount { expected: usize, actual: usize },
    /// One requested Rust argument type does not match the Garden declaration.
    ArgumentType {
        index: usize,
        expected: String,
        actual: String,
    },
}

impl std::fmt::Display for CallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Undefined { name } => write!(f, "function `{name}` is not defined"),
            Self::ReturnType { expected, actual } => {
                write!(f, "return type mismatch: expected {expected}, got {actual}")
            }
            Self::ArgumentCount { expected, actual } => {
                write!(
                    f,
                    "argument count mismatch: expected {expected}, got {actual}"
                )
            }
            Self::ArgumentType {
                index,
                expected,
                actual,
            } => write!(
                f,
                "argument type mismatch at index {index}: expected {expected}, got {actual}"
            ),
        }
    }
}

impl std::error::Error for CallError {}

impl<'p> Program<'p> {
    fn from_vm(vm: Vm<'p>, syscalls: Vec<BuiltinFn>) -> Self {
        let entry = vm.pc;
        Self {
            vm: RefCell::new(vm),
            entry,
            entry_native: None,
            syscalls,
            jit: None,
            funcs: HashMap::new(),
            signatures: BumpAlloc::new(),
        }
    }

    fn with_entry_native(mut self, entry_native: Option<BuiltinFn>) -> Self {
        self.entry_native = entry_native;
        self
    }

    /// Executes the top-level script and ignores its return register.
    ///
    /// Call this for scripts whose observable behavior is side effects, such
    /// as logging through an embedded package. Use [`Program::run_take`] when
    /// the final expression is a value needed by Rust.
    ///
    /// # Examples
    ///
    /// ```
    /// use purple_garden::{Pg, config};
    ///
    /// let mut config = config::Config::default();
    /// config.no_jit = true;
    /// let mut program = Pg::new().config(config).compile(br#"let answer = 42"#)?;
    /// program.run()?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn run(&mut self) -> Result<(), Anomaly> {
        let vm = self.vm.get_mut();
        vm.reset();
        if let Some(entry) = self.entry_native {
            // SAFETY: vm is uniquely borrowed, entry is the jit'd entry
            unsafe { purple_garden_runtime::enter_native((vm as *mut Vm).cast(), entry) };
            if let Some(anomaly) = vm.take_trap() {
                return Err(anomaly);
            }
            return Ok(());
        }
        vm.pc = self.entry;
        if vm.config.backtrace {
            vm.run::<true>(&self.syscalls)
        } else {
            vm.run::<false>(&self.syscalls)
        }
    }

    /// Runs the program and decodes the entry return value
    ///
    /// Top-level scripts return their final value-producing expression. If the
    /// script has no final value, use [`Program::run`] instead. Borrowed
    /// return values, such as `&str` and opaque handles, remain valid until
    /// the next mutable use of this program.
    ///
    /// # Examples
    ///
    /// ```
    /// use purple_garden::Pg;
    ///
    /// let mut program = Pg::new().compile(br#""violet""#)?;
    /// let value: &str = program.run_take()?;
    /// assert_eq!(value, "violet");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn run_take<'pg, T: FromVm<'pg>>(&'pg mut self) -> Result<T, Anomaly> {
        self.run()?;
        let vm: &'pg Vm = self.vm.get_mut();
        // SAFETY: r0 exists
        Ok(T::from_vm(vm, *unsafe { vm.r(0) }))
    }

    /// Looks up a named Garden function and checks its declaration against `Args` and `Ret`.
    ///
    /// The name is the function declaration name. Returns [`CallError::Undefined`] when the
    /// compiled source does not define that function and a signature variant of [`CallError`]
    /// when argument count, argument types or return type don't match.
    ///
    /// # Examples
    ///
    /// ```
    /// use purple_garden::Pg;
    ///
    /// let program = Pg::new()
    ///     .compile(br#"fn identity(value: Int) Int { value }"#)?;
    /// let identity = program.function::<i64, i64>("identity")?;
    /// assert_eq!(identity.call(42)?, 42);
    ///
    /// assert!(program.function::<i64, i64>("not_declared").is_err());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// A handle stays valid for the lifetime of the program and can be reused across calls:
    ///
    /// ```
    /// use purple_garden::Pg;
    ///
    /// let program = Pg::new().compile(br#"fn double(value: Int) Int { value * 2 }"#)?;
    /// let double = program.function::<i64, i64>("double")?;
    /// for i in 0..4i64 {
    ///     assert_eq!(double.call(i)?, i * 2);
    /// }
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// Every part of the signature is checked:
    ///
    /// ```
    /// use purple_garden::Pg;
    ///
    /// let program = Pg::new().compile(br#"fn add(a: Int b: Int) Int { a + b }"#)?;
    /// assert!(program.function::<(i64, i64), f64>("add").is_err());
    /// assert!(program.function::<i64, i64>("add").is_err());
    /// assert!(program.function::<(i64, f64), i64>("add").is_err());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn function<Args: CallArgs, Ret: PgType>(
        &self,
        name: &str,
    ) -> Result<Function<'_, 'p, Args, Ret>, CallError> {
        let (target, signature) = self.funcs.get(name).ok_or_else(|| CallError::Undefined {
            name: name.to_string(),
        })?;
        if Ret::TYPE != signature.ret {
            return Err(CallError::ReturnType {
                expected: signature.ret.to_string(),
                actual: Ret::TYPE.to_string(),
            });
        }

        let as_types = Args::TYPES;
        if as_types.len() != signature.args.len() {
            return Err(CallError::ArgumentCount {
                expected: signature.args.len(),
                actual: as_types.len(),
            });
        }

        for (i, arg) in as_types.iter().enumerate() {
            let expected_type = &signature.args[i].1;
            if arg != expected_type {
                return Err(CallError::ArgumentType {
                    index: i,
                    expected: expected_type.to_string(),
                    actual: arg.to_string(),
                });
            }
        }

        trace!("extracted `{}` handle: {:?}", name, target);
        Ok(Function {
            program: self,
            target: *target,
            types: PhantomData,
        })
    }

    /// # Safety
    ///
    /// `args` holds exactly the values `target` declares, each encoded as its Garden type.
    unsafe fn invoke(
        &self,
        vm: &mut Vm<'p>,
        target: CcCallTarget,
        args: &[Value],
    ) -> Result<Value, Anomaly> {
        vm.reset();

        for (i, a) in args.iter().enumerate() {
            // SAFETY: caller upholds # Safety, args fit the declared arity
            *unsafe { vm.r_mut(i) } = *a;
        }

        match target {
            CcCallTarget::Bc { pc } => {
                vm.pc = pc;
                if vm.config.backtrace {
                    vm.run::<true>(&self.syscalls)?;
                } else {
                    vm.run::<false>(&self.syscalls)?;
                }
            }
            CcCallTarget::Native {
                idx,
                returns_double,
            } => {
                let enter = if returns_double {
                    purple_garden_runtime::enter_native_double
                } else {
                    purple_garden_runtime::enter_native
                };
                // SAFETY: vm is uniquely borrowed, idx names a native entry of this program
                unsafe { enter((vm as *mut Vm).cast(), self.syscalls[idx as usize]) };
                if let Some(anomaly) = vm.take_trap() {
                    return Err(anomaly);
                }
            }
        };

        // SAFETY: r0 exists
        Ok(*unsafe { vm.r(0) })
    }
}

impl<Args, Ret> Function<'_, '_, Args, Ret> {
    /// Invokes the function with already encoded arguments and returns its raw return register.
    ///
    /// Skips encoding through [`IntoVm`](embed::IntoVm) and decoding through [`FromVm`], use
    /// [`Function::call`] for the encoded variant.
    ///
    /// # Safety
    ///
    /// - `args` holds exactly the number of values the function declares
    /// - Each already encoded as the matching Garden type,
    /// - The returned [`Value`] is decoded as the declared return type
    ///
    /// Violating this reinterprets raw VM words, so a mismatch on a
    /// pointer-backed type such as `Str` dereferences an arbitrary address.
    ///
    /// # Panics
    ///
    /// When called while another call of the same program is running.
    ///
    /// # Examples
    ///
    /// ```
    /// use purple_garden::{Pg, embed::Value};
    ///
    /// let program = Pg::new().compile(br#"fn add(a: Int b: Int) Int { a + b }"#)?;
    /// let add = program.function::<(i64, i64), i64>("add")?;
    ///
    /// let args: [Value; 2] = [40i64.into(), 2i64.into()];
    /// // SAFETY: args match add's signature
    /// let ret = unsafe { add.call_unchecked(&args)? };
    /// assert_eq!(ret.as_int(), 42);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// Skipping decoding is only sound while the encoding matches the declaration, decoding
    /// the same `Int` as a `Double` silently reads the word as an IEEE 754 bit pattern:
    ///
    /// ```
    /// use purple_garden::{Pg, embed::Value};
    ///
    /// let program = Pg::new().compile(br#"fn identity(value: Int) Int { value }"#)?;
    /// let identity = program.function::<i64, i64>("identity")?;
    ///
    /// // SAFETY: args match identity's signature
    /// let ret = unsafe { identity.call_unchecked(&[42i64.into()])? };
    /// assert_eq!(ret.as_int(), 42);
    /// assert_ne!(ret.as_f64(), 42.0);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub unsafe fn call_unchecked(&self, args: &[Value]) -> Result<Value, Anomaly> {
        let mut vm = self.program.vm.borrow_mut();
        // SAFETY: caller upholds # Safety
        unsafe { self.program.invoke(&mut vm, self.target, args) }
    }

    /// Invokes the function with arguments and decodes its return value into a Rust type.
    ///
    /// Arguments are passed through [`IntoVm`](embed::IntoVm) and the result through
    /// [`FromVm`]. Arguments are `()` for none, the value itself for one and a tuple otherwise.
    /// Both were checked against the declaration by [`Program::function`].
    ///
    /// The return value is owned: the next call may reuse what a borrowed one points into, use
    /// [`Program::run_take`] for borrowed values.
    ///
    /// # Panics
    ///
    /// When called while another call of the same program is running.
    ///
    /// # Examples
    ///
    /// ```
    /// use purple_garden::Pg;
    ///
    /// let program = Pg::new().compile(br#"fn add(a: Int b: Int) Int { a + b }"#)?;
    /// let add = program.function::<(i64, i64), i64>("add")?;
    /// assert_eq!(add.call((40, 2))?, 42);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// A function without a return type returns `()`:
    ///
    /// ```
    /// use purple_garden::Pg;
    ///
    /// let program = Pg::new()
    ///     .with_stdlib()
    ///     .compile(br#"
    /// import "io"
    /// fn log(value: Int) { io.println(value) }
    /// "#)?;
    /// let log = program.function::<i64, ()>("log")?;
    /// log.call(42)?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// A function without arguments is called with `()`:
    ///
    /// ```
    /// use purple_garden::Pg;
    ///
    /// let program = Pg::new().compile(br#"fn answer() Int { 42 }"#)?;
    /// let answer = program.function::<(), i64>("answer")?;
    /// assert_eq!(answer.call(())?, 42);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn call(&self, args: Args) -> Result<Ret, Anomaly>
    where
        Args: CallArgs,
        Ret: for<'vm> FromVm<'vm>,
    {
        let mut vm = self.program.vm.borrow_mut();
        let args = args.inner(&mut vm);
        // SAFETY: Program::function checked args and return type against the declaration
        let ret = unsafe { self.program.invoke(&mut vm, self.target, args.as_ref()) }?;
        Ok(Ret::from_vm(&vm, ret))
    }
}

fn compile<'i, A: Allocator + Clone + 'i>(
    config: &config::Config,
    input: &'i [u8],
    libs: &[&'i Pkg],
    stdlib: bool,
    unsafe_stdlib: bool,
    alloc: A,
) -> Result<Program<'i>, Diagnostic> {
    let arena = BumpAlloc::new_in(alloc.clone());
    // Reset after every phase, so the next one reuses its already touched pages.
    let mut scratch = BumpAlloc::new_in(alloc.clone());
    let parse = parser::Parser::new(lex::Lexer::new(input), &arena, &scratch).parse_collect();
    scratch.reset();
    if let Some(diagnostic) = parse.diagnostics.into_iter().next() {
        return Err(diagnostic);
    }
    let ast = parse
        .ast
        .expect("parser returned no diagnostics and no AST");

    let stdlib = stdlib_packages(stdlib, unsafe_stdlib);

    let types = BumpAlloc::new_in(alloc.clone());
    let typecheck = Typechecker::new(&ast, &types, &scratch)
        .with_libs(libs.to_vec())
        .with_stdlib(stdlib)
        .check();
    scratch.reset();
    if let Some(diagnostic) = typecheck.diagnostics.into_iter().next() {
        return Err(diagnostic);
    }

    let ir_arena = BumpAlloc::new_in(alloc.clone());
    let mut ir = lower::Lower::new_in(&scratch)
        .with_libs(libs.to_vec())
        .with_stdlib(stdlib)
        .ir_from_types(&ast, typecheck.types, &ir_arena)?;
    scratch.reset();
    if config.opt >= 1 {
        purple_garden_opt::ir(&mut ir, &scratch);
        scratch.reset();
    }

    let mut cc = bc::Cc::new_in(&scratch, alloc.clone());
    let arena = cc
        .compile(config, &ir, PageAlloc {})
        .map_err(|msg| Diagnostic::new(msg, Span::new(0, 0)))?;
    if config.opt >= 1 {
        purple_garden_opt::bc(&mut cc.buf);
        cc.compact_nops();
    }

    let signatures = BumpAlloc::new();
    let funcs: HashMap<_, _> =
        cc.functions
            .values()
            .filter_map(|f| {
                let (name, ft) = typecheck.functions.get_key_value(f.name())?;
                let name = copy_str(&signatures, name);
                let ft =
                    FunctionType {
                        args: signatures.alloc_slice(ft.args.iter().map(|(arg, ty)| {
                            (copy_str(&signatures, arg), ty.copy_in(&signatures))
                        })),
                        ret: ft.ret.copy_in(&signatures),
                        with_slots: ft.with_slots,
                    };
                // SAFETY: everything `name` and `ft` borrow lives in the chunks of `signatures`, which
                // the program owns and drops after `funcs`, moving the program does not move them.
                let entry: (&'i str, FunctionType<'i>) = unsafe { std::mem::transmute((name, ft)) };
                Some((entry.0, (CcCallTarget::from(f), entry.1)))
            })
            .collect();

    let (vm, syscalls, _debug, entry_native_idx) = cc.finalize(
        VmConfig {
            backtrace: config.backtrace,
            no_gc: config.no_gc,
            stack_size: config.stack_size,
        },
        alloc,
    );
    let entry_native = entry_native_idx.map(|idx| syscalls[idx as usize]);
    let mut program = Program::from_vm(vm, syscalls).with_entry_native(entry_native);
    program.funcs = funcs;
    program.signatures = signatures;
    program.jit = arena;
    Ok(program)
}

fn copy_str<'a>(arena: &'a BumpAlloc, s: &str) -> &'a str {
    std::str::from_utf8(arena.alloc_slice(s.bytes())).expect("copied from a str")
}

fn stdlib_packages(enabled: bool, unsafe_enabled: bool) -> &'static [Pkg] {
    if !enabled {
        return &[];
    }

    if unsafe_enabled {
        purple_garden_std::STD
    } else {
        purple_garden_std::SAFE_STD
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn program_can_run_bytecode_twice() {
        let mut config = config::Config::default();
        config.no_jit = true;
        let mut program = Pg::new()
            .config(config)
            .compile(b"42")
            .expect("program should compile");

        assert_eq!(program.run_take::<i64>().unwrap(), 42);
        assert_eq!(program.run_take::<i64>().unwrap(), 42);
    }

    #[test]
    fn compile_collects_signatures_for_bytecode_and_native_targets() {
        for (no_jit, want_native) in [(true, false), (false, true)] {
            let mut config = config::Config::default();
            config.no_jit = no_jit;
            let program = Pg::new()
                .config(config)
                .compile(b"fn used(value:Int) Int { value }\nfn unused(a:Str) Str { a }\nused(1)")
                .expect("program should compile");

            let (target, signature) = program.funcs.get("used").expect("`used` is collected");
            assert_eq!(
                matches!(target, CcCallTarget::Native { .. }),
                want_native,
                "no_jit={no_jit}"
            );
            assert_eq!(signature.args, vec![("value", embed::Type::Int)]);
            assert_eq!(signature.ret, embed::Type::Int);
            assert!(program.funcs.contains_key("unused"));
            assert!(!program.funcs.contains_key("entry"));
        }
    }

    #[test]
    fn call_error_reports_signature_mismatches_and_runtime_traps() {
        let mut config = config::Config::default();
        config.no_jit = true;
        let program = Pg::new()
            .config(config)
            .compile(b"fn divide(a: Int b: Int) Int { a / b }")
            .expect("program should compile");

        assert!(matches!(
            program.function::<(i64, i64), i64>("missing"),
            Err(CallError::Undefined { name }) if name == "missing"
        ));

        assert!(matches!(
            program.function::<(i64, i64), f64>("divide"),
            Err(CallError::ReturnType { expected, actual })
                if expected == "Int" && actual == "Double"
        ));

        assert!(matches!(
            program.function::<i64, i64>("divide"),
            Err(CallError::ArgumentCount {
                expected: 2,
                actual: 1
            })
        ));

        assert!(matches!(
            program.function::<(i64, f64), i64>("divide"),
            Err(CallError::ArgumentType {
                index: 1,
                expected,
                actual
            }) if expected == "Int" && actual == "Double"
        ));

        let divide = program
            .function::<(i64, i64), i64>("divide")
            .expect("function exists");
        assert!(matches!(
            divide.call((1, 0)),
            Err(Anomaly::DivisionByZero { .. })
        ));
    }
}
