pub use self::result::PACKAGE;

#[purple_garden_macros::pg_pkg(runtime = purple_garden_runtime)]
/// Package result creates, inspects, unpacks and modifies optionals.
// TODO: result.some and result.none should lower to ir nodes instead of builtin calls. result.none
// has no argument to bind T from, so it needs T from its context before it can exist.
#[allow(clippy::module_inception)]
pub mod result {
    use purple_garden_runtime::Slot;

    /// Wraps `inner` in an optional.
    ///
    /// ## Examples
    ///
    /// ```garden
    /// import "result"
    ///
    /// result.some(42)
    /// ```
    #[pg_fn(with_slots)]
    pub fn some(ok: Slot<"T">) -> Result<Slot<"T">, ()> {
        Ok(ok)
    }

    /// Returns the value `a` holds, `default` if it is None.
    ///
    /// ## Examples
    ///
    /// ```garden
    /// import ("result" "str")
    ///
    /// result.or_else(str.get("garden" 9) 0)
    /// ```
    #[pg_fn(with_slots)]
    pub fn or_else(opt: Result<Slot<"T">, Slot<"E">>, default: Slot<"T">) -> Slot<"T"> {
        opt.unwrap_or(default)
    }
}
