# Patternmatching in purple garden

Since the only control flow primitive in garden is match, the only error
handling primitive is Result<T,E> and the only iteration primitive is
recursion, pattern matching is integral to writing clean decoders,
interpreters, parser and everything else that transforms or acts on data
(basically all programs i guess?)

So first things first, both in let and match definitions, pattern matching is allowed.


## Types of pattern matching

### Atoms

### Records, Arrays and destructuring

### Results

```garden
import ("fs" "io" "os")

# this panics on fs.read producing an Err with the error; 
# it is equivalent to importing the result package and 
# calling result.unwrap(fs.read("/etc/hostname"))
let Ok(out) = fs.read("/etc/hostname")

let out = match fs.read("/etc/hostname") {
    Ok(inner) { inner }
    _ {
        io.println("something terrible happend: we probably arent on a unix system :O")
        os.exit(1)
    }
}
```

### Buffers

Buffers can be matched via layout description, where the names for their parts
are assigned to variables in the body of the case.

- `x:N`: unsigned integer, N bits, big endian
- `x:Ns`: for signed integers
- `_:N`: to ignore a part
- `x:Nle` / `x:Nbe`: explicit byte order
- `x:buf(n)`: slice of n bytes; `x`: the rest of the buffer
- later part definitions can depend on earlier definitions, for example:
    ```garden
    # length prefixed message, panics if data doesn't fit, just like let Ok(...)
    let <<len:32le payload:buf(len) rest>> = data
    # further process the payload
    ```

Decoding instructions in a stupid interpreter:

```garden
type Tag (
    AddImm
    SubImm
    MulImm
    DivImm
)

type Trap (
    InvalidInstr
    DivByZero
)

fn step(acum: Int, instr: Array<Byte>) Result<Int Trap> {
    match instr {
        <<tag:5 _:5 imm:22>> {
            match tag {
                Tag.AddImm { Ok(acum+imm) }
                Tag.MulImm { Ok(acum*imm) }
                Tag.SubImm { Ok(acum-imm) }
                Tag.DivImm {
                    match imm {
                        0 { Err(Trap.DivByZero) }
                        _ { Ok(acum/imm) }
                    }
                }
                _ { Err(Trap.InvalidInstr) }
            }
        }
        _ { Err(Trap.InvalidInstr) }
    }
}
```

### Regular expressions
