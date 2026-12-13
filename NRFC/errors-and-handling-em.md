# Errors and handling them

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
    throw new Error("Something else");
  }
}

try {
    mylanguagesucksandiamanidiot("-1")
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
they are values [error handling and
go](https://go.dev/blog/error-handling-and-go):

```go
func Read5BytesofAFileWithMe(path string) ([5]byte, error) {
    f, err := os.Open(path)
    if err != nil {
        return nil, err
    }
    buf := [5]byte{}
    amount, err := os.Read(buf[..])
    if amount != 5 {
        return nil, errors.New("not exactly 5 bytes read")
    }
    if err != nil {
        return nil, err
    }
    return buf
}
```

Ofc error handling is solved with Rusts way of dealing with them
via ? and enum variants, but since i dont want the user to create enums
themselfs and still have a nicely integrated and performant way of dealing with
errors, i present: Purple gardens error handling story:

```garden
fn unwrap_ze_string(input: Result<Str>) Result<Int> {
    let inner = try input # dealing with a failure by bubbling it up to the caller
    Ok(str.len(inner)) # creating a success by wrapping its value
}
```

## Producing successes and failures with Ok/Err

## Using successes and bubbling failures up with try

## The garden/result package

## Why is there no Maybe/Option/<insert fp concept here>

