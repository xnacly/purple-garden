pub const DEFAULT_STACK_SIZE: usize = 1;
pub const MIB: usize = 1 << 20;

#[derive(Clone, Debug)]
#[cfg_attr(feature = "cli", derive(clap::Args))]
pub struct Config {
    /// Set optimisation level. Higher levels may increase compile time.
    ///
    /// Though pgs passes are small, efficient and targetted.
    ///
    /// O0  No optimization.
    ///
    /// O1  Fast local optimizations.
    ///
    /// O2  Whole-function optimization.
    ///
    /// O3  Aggressive optimization prioritizing runtime performance.
    #[cfg_attr(feature = "cli", arg(short = 'O', default_value_t = Config::default().opt))]
    pub opt: usize,

    /// Dump generated code.
    ///
    /// -D prints readable bytecode and named native machine code.
    ///
    /// -DD writes a minimal relocatable ELF object to stdout, including relocation data for runtime
    ///     functions, for instance to be passed to objdump:
    ///
    ///    objdump -dr (purple-garden -d -DD examples/fib.garden | psub)
    ///
    /// Dumping does not stop execution. Add -d when stdout must contain only
    /// the dump, particularly with -DD.
    #[cfg_attr(feature = "cli", arg(short = 'D', long, action = clap::ArgAction::Count))]
    pub disassemble: u8,

    /// Generate backtraces for function calls
    ///
    /// Technically a brain child of my interview at apple in which we talked about ways of implementing
    /// backtraces for error display for javascript.
    #[cfg_attr(feature = "cli", arg(short = 'B', long))]
    pub backtrace: bool,

    /// Disable garbage collection
    #[cfg_attr(feature = "cli", arg(long))]
    pub no_gc: bool,

    /// Disable Just In Time compilation
    #[cfg_attr(feature = "cli", arg(long))]
    pub no_jit: bool,

    /// Write `/tmp/perf-<pid>.map`, naming jitted functions for perf.
    ///
    ///    perf record --call-graph lbr -- purple-garden --perf-map examples/fib.garden
    #[cfg_attr(feature = "cli", arg(long))]
    pub perf_map: bool,

    /// MiB of register windows, call frames and slots the vm runs on, exceeding it raises a
    /// stack overflow.
    #[cfg_attr(feature = "cli", arg(long, default_value_t = DEFAULT_STACK_SIZE))]
    pub stack_size: usize,
}

impl Config {
    #[must_use]
    pub const fn default() -> Self {
        Config {
            opt: 1,
            disassemble: 0,
            backtrace: false,
            no_gc: false,
            no_jit: false,
            perf_map: false,
            stack_size: DEFAULT_STACK_SIZE,
        }
    }
}
