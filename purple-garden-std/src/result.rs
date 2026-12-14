pub use self::result::PACKAGE;

#[purple_garden_macros::pg_pkg(runtime = purple_garden_runtime)]
/// Package result creates, inspects, unpacks and modifies results.
#[allow(clippy::module_inception)]
pub mod result {
    use purple_garden_runtime::Slot;

    /// Returns the value `r` holds, `default` if it is an Err.
    ///
    /// ## Examples
    ///
    /// ```garden
    /// import ("result" "str")
    ///
    /// result.unwrap_or(str.get("garden" 9) 0)
    /// ```
    #[pg_fn(with_slots)]
    pub fn unwrap_or(r: Result<Slot<"T">, Slot<"E">>, default: Slot<"T">) -> Slot<"T"> {
        r.unwrap_or(default)
    }

    /// Returns the value `r` holds, panics if it is an Err.
    ///
    /// ## Examples
    ///
    /// ```garden
    /// import ("result" "str")
    ///
    /// result.unwrap(str.get("garden" 0))
    /// ```
    #[pg_fn(with_slots)]
    pub fn unwrap(r: Result<Slot<"T">, Slot<"E">>) -> Slot<"T"> {
        r.unwrap()
    }
}
