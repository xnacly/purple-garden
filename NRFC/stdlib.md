# Standard library process

- [x] io
  - [x] println
  - [x] print
- [ ] io/fs
  - [ ] read
  - [ ] write
  - [ ] create
  - [ ] mkdir
- [ ] unsafe/runtime
  - [ ] cycles
  - [x] allocs
  - [x] used
- [ ] str
  - [x] contains
  - [x] get
  - [x] slice
  - [ ] lines
  - [ ] find
  - [x] repeat
  - [ ] split
  - [ ] lower
  - [ ] upper
  - [ ] trim
  - [ ] from(Array<Byte>)
  - [x] from(Int)
  - [x] from(Double)
- [ ] map(K,V)
  - [ ] has(K) -> bool
  - [ ] put(K,V)
  - [ ] get(K) -> Result<V>
  - [ ] len
- [ ] arr(T)
  - [ ] range
  - [ ] join
  - [ ] sum
  - [ ] flat
  - [ ] get(idx) -> Result<T>
- [ ] result(T)
  - [x] unwrap_or(Result<T E>, T) -> T
- [ ] cmp
  - [ ] min(T,T) -> T
  - [ ] max(T,T) -> T

    ```rust
      #[pg_pkg]
      pub mod cmp {
          /// Ok(value) when cond is true, Err(()) otherwise.
          #[pg_fn(pure)]
          pub fn and<T>(cond: bool, value: T) -> Result<T, ()>

          /// Err(()) when cond is true, Ok(value) otherwise.
          #[pg_fn(pure)]
          pub fn or<T>(cond: bool, value: T) -> Result<T, ()>

          /// t when cond is true, f otherwise.
          #[pg_fn(pure)]
          pub fn either<T>(cond: bool, t: T, f: T) -> T
      }
    ```
- [ ] cmd
    - [ ] run(Array<Str>)
    - [ ] run_with(Record<cmd:Str args:Str env:Record<key:Str val:Str> ...>)
