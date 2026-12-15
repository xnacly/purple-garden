# Errors and handling them

> WIP: this document is a work in progresssssss

Errors happen and I am part of the group of people despising throwing and
catching exceptions (looking at you Java, C++ and JavaScript):

```javascript
function mylanguagesucksandiamanidiot(input) {
    try {
        const decoded = decodeURIComponent(input);

        const port = parseInt(decoded, 10);
        if (isNaN(port) || port <= 0) {
            throw new Error("Port is not a number or negative");
        }
        return port;
    } catch (e) {
        throw e;
    }
}

try {
    mylanguagesucksandiamanidiot("")
} catch (e) {
    console.error(e)
}
```

While i also fucking HATE errno (okay, so we set this constant and then we also
return a sentinel, how nice):

```c
int process(const char *path, char **out) {
    FILE *f = NULL;
    char *buf = NULL, *result = NULL;
    int ret = -1, saved_errno = 0;

    *out = NULL;
    f = fopen(path, "r");
    if (!f) goto fail;

    buf = malloc(4096);
    if (!buf) goto fail;

    if (!fgets(buf, 4096, f)) goto fail;
    result = strdup(buf);
    if (!result) goto fail;

    *out = result; result = NULL;
    ret = 0;
    goto cleanup;

fail:
    saved_errno = errno ? errno : EIO;
cleanup:
    free(buf);
    free(result);
    if (f && fclose(f) && ret == 0) {
        saved_errno = errno;
        free(*out); *out = NULL;
        ret = -1;
    }
    if (ret < 0) errno = saved_errno;
    return ret;
}
```

And am not particulary fond of the go way of handling errors, though at least
they are values, see [error handling and
go](https://go.dev/blog/error-handling-and-go):

```go
package main

import (
	"errors"
	"os"
)

func Read5BytesofAFileWithMe(path string) ([5]byte, error) {
	buf := [5]byte{}

	f, err := os.Open(path)
	if err != nil {
		return buf, err
	}
    defer f.Close()
	amount, err := f.Read(buf[:])
	if err != nil {
		return buf, err
	}
    if amount != 5 {
        return buf, errors.New("not exactly 5 bytes read")
    }
	return buf, nil
}

func main() {
	if b, err := Read5BytesofAFileWithMe("/etc/hostname"); err != nil {
		panic(err)
	} else {
		println(string(b[:]))
	}
}
```

Ofc error handling is solved with Rusts way of dealing with them
via ? and enum variants, but since i dont want the user to create enums
themselfs and still have a nicely integrated and performant way of dealing with
errors, i present: Purple gardens error handling story:

```garden
import ("fs" "result" "str" "bytes")

fn read_5_bytes(path: Str) Result<Str> {
    # where fs.read(Str) Result<Array<Int> fs.FsError>
    let b = try fs.read(path) 
    # where bytes.slice(Array<Int> Int Int) Result<Array<Int>>
    let b = try bytes.slice(b 0 5) 
    # where str.from(Array<Int>) Result<Str>
    Ok(try str.from(b))
}
```

THere are two ways of defining Results:

- `Result<T,E>` where `T`&`E` are any and all types
- `Result<T>` where `E` is implictly Void

## Producing successes and failures with Ok/Err

Pretty straight forward, wrap sucess in Ok, wrap failure in Err, thats it.
Ok(T) and Err(E) have to match the function signatures Result<T,E>. 

```garden
fn do_i_like_this_with_ctx(dish: Str) Result<Str Str> {
    match {
        "truffles" == dish { Err("oh god, the stank") }
        "noodles" == dish { Ok("fucking love it") }
        "pizza" == dish { Ok("fucking love it") }
        _ { Err("nah") }
    }
}

fn do_i_like_this(dish: Str) Result<Str> {
    Ok("i like it all :O")
}
```

## Using successes and bubbling failures up with try

```garden
fn do_i_like_this_with_ctx(dish: Str) Result<Str Str> {
    match {
        "truffles" == dish { Err("oh god, the stank") }
        "noodles" == dish { Ok("fucking love it") }
        "pizza" == dish { Ok("fucking love it") }
        _ { Err("nah") }
    }
}

fn do_i_like_this(dish: Str) Result<Str> {
    # using try and then wrapping it to drop the Error value, secret trick
    Ok(try do_i_like_this_with_ctx(dish))
}
let _ = try do_i_like_this("truffle")
```

In `do_i_like_this` the `try` and wrap is a pattern to drop the `E`(`Str`)
value from `do_i_like_this_with_ctx`, since `fn do_i_like_this(dish: Str)
Result<Str>` defines `E` as `Void`.

## The result package

| function                         | signature                                          |
| -------------------------------- | -------------------------------------------------- |
| `result.unwrap(r)`               | `Result<T E>` -> `T`, terminates on Err            |
| `result.unwrap_or(r default)`    | `Result<T E> T` -> `T`                             |
| `result.is_ok(r)`                | `Result<T E>` -> `Bool`                            |
| `result.is_err(r)`               | `Result<T E>` -> `Bool`                            |
| `result.ok(r)`                   | `Result<T E>` -> `Result<T>`                       |
| `result.err(r)`                  | `Result<T E>` -> `Result<E>`                       |
| `result.and(a b)`                | `Result<T E> Result<U E>` -> `Result<U E>`         |
| `result.or(a b)`                 | `Result<T E> Result<T F>` -> `Result<T F>`         |
| `result.flatten(r)`              | `Result<Result<T E> E>` -> `Result<T E>`           |

```garden
import ("result" "str")

let first = str.get("garden" 0)
let none = str.get("garden" 9)

result.is_ok(first)                       # true
result.unwrap_or(none 0)                  # 0
result.unwrap(result.or(none first))      # 103
result.is_err(result.and(none first))     # true
result.unwrap(result.flatten(Ok(first)))  # 103
```

## Why is there no Maybe/Option/<insert fp concept here>

`Maybe<T>` would just a repeat of `Result<T>`, why add another primitive.
