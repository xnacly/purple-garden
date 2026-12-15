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

    /// Returns the value `r` holds, terminates the program if it is an Err.
    ///
    /// ## Examples
    ///
    /// ```garden
    /// import ("result" "str")
    ///
    /// result.unwrap(str.get("garden" 0))
    /// ```
    #[pg_fn(with_slots, intrinsic = Unwrap)]
    pub fn unwrap(r: Result<Slot<"T">, Slot<"E">>) -> Slot<"T"> {
        let _ = r;
        unreachable!("lowered to a Check::IsOk assert and a payload load")
    }

    /// Returns true if `r` is an Ok.
    ///
    /// ## Examples
    ///
    /// ```garden
    /// import ("result" "str")
    ///
    /// result.is_ok(str.get("garden" 0))
    /// ```
    #[pg_fn(with_slots)]
    pub fn is_ok(r: Result<Slot<"T">, Slot<"E">>) -> bool {
        r.is_ok()
    }

    /// Returns true if `r` is an Err.
    ///
    /// ## Examples
    ///
    /// ```garden
    /// import ("result" "str")
    ///
    /// result.is_err(str.get("garden" 9))
    /// ```
    #[pg_fn(with_slots)]
    pub fn is_err(r: Result<Slot<"T">, Slot<"E">>) -> bool {
        r.is_err()
    }

    /// Returns `r` with its error dropped.
    ///
    /// ## Examples
    ///
    /// ```garden
    /// import ("result" "str")
    ///
    /// result.ok(str.get("garden" 9))
    /// ```
    #[pg_fn(with_slots)]
    pub fn ok(r: Result<Slot<"T">, Slot<"E">>) -> Result<Slot<"T">, ()> {
        r.map_err(|_| ())
    }

    /// Returns the error of `r` as an Ok, Err if `r` is an Ok.
    ///
    /// ## Examples
    ///
    /// ```garden
    /// import ("result" "str")
    ///
    /// result.err(str.get("garden" 9))
    /// ```
    #[pg_fn(with_slots)]
    pub fn err(r: Result<Slot<"T">, Slot<"E">>) -> Result<Slot<"E">, ()> {
        match r {
            Ok(_) => Err(()),
            Err(e) => Ok(e),
        }
    }

    /// Returns `b` if `a` is an Ok, the error of `a` otherwise.
    ///
    /// ## Examples
    ///
    /// ```garden
    /// import ("result" "str")
    ///
    /// result.and(str.get("garden" 0) str.get("garden" 1))
    /// ```
    #[pg_fn(with_slots)]
    pub fn and(
        a: Result<Slot<"T">, Slot<"E">>,
        b: Result<Slot<"U">, Slot<"E">>,
    ) -> Result<Slot<"U">, Slot<"E">> {
        a.and(b)
    }

    /// Returns `a` if it is an Ok, `b` otherwise.
    ///
    /// ## Examples
    ///
    /// ```garden
    /// import ("result" "str")
    ///
    /// result.or(str.get("garden" 9) str.get("garden" 0))
    /// ```
    #[pg_fn(with_slots)]
    pub fn or(
        a: Result<Slot<"T">, Slot<"E">>,
        b: Result<Slot<"T">, Slot<"F">>,
    ) -> Result<Slot<"T">, Slot<"F">> {
        a.or(b)
    }

    /// Returns the Result `r` holds, the error of `r` if it is an Err.
    ///
    /// ## Examples
    ///
    /// ```garden
    /// import ("result" "str")
    ///
    /// result.flatten(Ok(str.get("garden" 0)))
    /// ```
    #[pg_fn(with_slots)]
    pub fn flatten(
        r: Result<Result<Slot<"T">, Slot<"E">>, Slot<"E">>,
    ) -> Result<Slot<"T">, Slot<"E">> {
        r.flatten()
    }
}
