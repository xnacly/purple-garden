pub use self::result::PACKAGE;

#[purple_garden_macros::pg_pkg(runtime = purple_garden_runtime)]
/// Package result creates, inspects, unpacks and modifies optionals.
#[allow(clippy::module_inception)]
pub mod result {
    use purple_garden_runtime::Slot;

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
    pub fn or_else(r: Result<Slot<"T">, Slot<"E">>, default: Slot<"T">) -> Slot<"T"> {
        r.unwrap_or(default)
    }

    #[pg_fn(with_slots)]
    pub fn unwrap(r: Result<Slot<"T">, Slot<"E">>) -> Slot<"T"> {
        r.unwrap()
    }
}
