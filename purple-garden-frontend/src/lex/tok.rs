use std::marker::PhantomData;

macro_rules! define_keywords {
    (
        keywords {
            $($keyword_variant:ident => {
                name: $keyword_name:literal,
                kind: $keyword_kind:literal,
                doc: $keyword_doc:expr
            }),+ $(,)?
        }
        types {
            $($type_variant:ident => {
                name: $type_name:literal,
                doc: $type_doc:expr
            }),+ $(,)?
        }
    ) => {
        #[derive(Debug, Clone, PartialEq, Eq, Copy)]
        pub enum Type {
            Eof,
            BraceLeft,
            BraceRight,
            Plus,
            Minus,
            Asteriks,
            Slash,
            Percent,
            Equal,
            DoubleEqual,
            LessThan,
            LessEqual,
            GreaterThan,
            GreaterEqual,
            Ampersand,
            Pipe,
            Exclaim,
            NotEqual,
            Question,
            Colon,
            Dot,
            BraketLeft,
            BraketRight,
            CurlyLeft,
            CurlyRight,

            /// compile time known string
            S,
            /// Double
            D,
            /// integer
            I,
            /// literal identifier
            Ident,
            /// documentation comment
            Doc,

            $(
                $keyword_variant,
            )+
            $(
                $type_variant,
            )+
        }

        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub struct KeywordDoc {
            pub name: &'static str,
            pub kind: &'static str,
            pub doc: &'static str,
        }

        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub struct TypeDoc {
            pub name: &'static str,
            pub doc: &'static str,
        }

        pub const KEYWORD_DOCS: &[KeywordDoc] = &[
            $(
                KeywordDoc {
                    name: $keyword_name,
                    kind: $keyword_kind,
                    doc: $keyword_doc,
                },
            )+
        ];

        pub const TYPE_DOCS: &[TypeDoc] = &[
            $(
                TypeDoc {
                    name: $type_name,
                    doc: $type_doc,
                },
            )+
        ];

        #[must_use]
        pub fn keyword_doc(name: &str) -> Option<&'static KeywordDoc> {
            KEYWORD_DOCS.iter().find(|doc| doc.name == name)
        }

        #[must_use]
        pub fn type_doc(name: &str) -> Option<&'static TypeDoc> {
            TYPE_DOCS.iter().find(|doc| doc.name == name)
        }

        impl Type {
            #[must_use]
            pub fn from_keyword(inner: &str) -> Option<Self> {
                Some(match inner {
                    $(
                        $keyword_name => Type::$keyword_variant,
                    )+
                    $(
                        $type_name => Type::$type_variant,
                    )+
                    _ => return None,
                })
            }

            #[must_use]
            pub fn as_str(&self) -> &'static str {
                match self {
                    Type::Eof => "eof",
                    Type::BraceLeft => "(",
                    Type::BraceRight => ")",
                    Type::Plus => "+",
                    Type::Minus => "-",
                    Type::Asteriks => "*",
                    Type::Slash => "/",
                    Type::Percent => "%",
                    Type::Equal => "=",
                    Type::DoubleEqual => "==",
                    Type::LessThan => "<",
                    Type::LessEqual => "<=",
                    Type::GreaterThan => ">",
                    Type::GreaterEqual => ">=",
                    Type::Ampersand => "&",
                    Type::Pipe => "|",
                    Type::Exclaim => "!",
                    Type::NotEqual => "!=",
                    Type::Question => "?",
                    Type::Dot => ".",
                    Type::Colon => ":",
                    Type::BraketLeft => "[",
                    Type::BraketRight => "]",
                    Type::CurlyLeft => "{",
                    Type::CurlyRight => "}",
                    Type::S => "string",
                    Type::Doc => "doc comment",
                    Type::D => "double",
                    Type::I => "integer",
                    Type::Ident => "identifier",
                    $(
                        Type::$keyword_variant => $keyword_name,
                    )+
                    $(
                        Type::$type_variant => $type_name,
                    )+
                }
            }
        }
    };
}

define_keywords! {
    keywords {
        Import => {
            name: "import",
            kind: "keyword",
            doc: concat!(
                "Imports a standard library package into the current file.\n\n",
                "## Examples:\n\n",
                "```garden\n",
                "import \"testing\"\n",
                "\n",
                "import (\"testing\" \"str\")\n",
                "let label = str.concat(\"steps: \" str.from(42))\n",
                "testing.assert(str.contains(label \"steps\"))\n",
                "```"
            )
        },
        Extern => {
            name: "extern",
            kind: "keyword",
            doc: concat!(
                "Declares external package signatures for typechecking and tooling.\n\n",
                "## Examples:\n\n",
                "```garden\n",
                "extern \"counter\" {\n",
                "    fn new(value: Int) Foreign<Counter>\n",
                "}\n",
                "```"
            )
        },
        Let => {
            name: "let",
            kind: "keyword",
            doc: concat!(
                "Binds the result of an expression to a local name.\n\n",
                "## Examples:\n\n",
                "```garden\n",
                "let answer = 42\n",
                "\n",
                "let base = 100\n",
                "let offset = 5\n",
                "base + offset\n",
                "```"
            )
        },
        Fn => {
            name: "fn",
            kind: "keyword",
            doc: concat!(
                "Declares a function with typed arguments, an optional return type, and a body.\n\n",
                "## Examples:\n\n",
                "```garden\n",
                "fn inc(x:Int) Int { x + 1 }\n",
                "\n",
                "fn factorial(n:Int acc:Int) Int {\n",
                "    match {\n",
                "        n == 0 { acc }\n",
                "        _ { factorial(n-1 n*acc) }\n",
                "    }\n",
                "}\n",
                "```"
            )
        },
        Match => {
            name: "match",
            kind: "keyword",
            doc: concat!(
                "Selects the first branch whose condition is true, or the default branch.\n\n",
                "## Examples:\n\n",
                "```garden\n",
                "let ready = true\n",
                "match {\n",
                "    ready { 1 }\n",
                "    _ { 0 }\n",
                "}\n",
                "\n",
                "let n = -7\n",
                "let sign = match {\n",
                "    n > 0 { 1 }\n",
                "    n < 0 { -1 }\n",
                "    _ { 0 }\n",
                "}\n",
                "```"
            )
        },
        Underscore => {
            name: "_",
            kind: "keyword",
            doc: concat!(
                "Ignores a value: `let _ = <expr>` evaluates and drops it, which also silences \
                 the unused Result error, and `_ { ... }` is the default branch of a match.\n\n",
                "## Examples:\n\n",
                "```garden\n",
                "import \"str\"\n",
                "\n",
                "let _ = str.get(\"garden\" 0)\n",
                "\n",
                "match {\n",
                "    1 > 2 { 1 }\n",
                "    _ { 0 }\n",
                "}\n",
                "```"
            )
        },
        As => {
            name: "as",
            kind: "keyword",
            doc: concat!(
                "Casts an expression to another type when the conversion is supported.\n\n",
                "## Examples:\n\n",
                "```garden\n",
                "let x = 10 as Double\n",
                "\n",
                "let pixel = 42\n",
                "let x = (pixel as Double) / 100.0 - 1.5\n",
                "```"
            )
        },
        Ok => {
            name: "Ok",
            kind: "keyword",
            doc: concat!(
                "Wraps a value as the success of a Result, `Ok()` for a Void one. The error type \
                 comes from where the Result is expected, Void otherwise.\n\n",
                "## Examples:\n\n",
                "```garden\n",
                "fn parse_digit(c:Int) Result<Int Str> {\n",
                "    match {\n",
                "        c < 48 | c > 57 { Err(\"not a digit\") }\n",
                "        _ { Ok(c - 48) }\n",
                "    }\n",
                "}\n",
                "```"
            )
        },
        Err => {
            name: "Err",
            kind: "keyword",
            doc: concat!(
                "Wraps a value as the failure of a Result, `Err()` for a Void one. The success \
                 type comes from where the Result is expected, Void otherwise.\n\n",
                "## Examples:\n\n",
                "```garden\n",
                "fn non_empty(s:Str) Result<Str> {\n",
                "    match {\n",
                "        s == \"\" { Err() }\n",
                "        _ { Ok(s) }\n",
                "    }\n",
                "}\n",
                "```"
            )
        },
        Try => {
            name: "try",
            kind: "keyword",
            doc: concat!(
                "Unwraps the value of an Ok, or returns the Err from the enclosing function, \
                 which has to return a Result with the same error type. A function returning \
                 `Result<T>` accepts any error type, `try` drops the error and returns `Err()`.\n\n",
                "## Examples:\n\n",
                "```garden\n",
                "import \"str\"\n",
                "\n",
                "fn first_byte(s:Str) Result<Int> {\n",
                "    let b = try str.get(s 0)\n",
                "    Ok(b + 1)\n",
                "}\n",
                "\n",
                "fn parse(s:Str) Result<Int Str> {\n",
                "    match {\n",
                "        s == \"\" { Err(\"empty\") }\n",
                "        _ { Ok(1) }\n",
                "    }\n",
                "}\n",
                "\n",
                "# the Str error of parse is dropped\n",
                "fn parse_twice(s:Str) Result<Int> {\n",
                "    Ok(try parse(s) + try parse(s))\n",
                "}\n",
                "```"
            )
        },
        True => {
            name: "true",
            kind: "literal",
            doc: concat!(
                "Boolean true literal.\n\n",
                "## Examples:\n\n",
                "```garden\n",
                "let enabled = true\n",
                "\n",
                "let len = 12\n",
                "let non_empty = match {\n",
                "    len > 0 { true }\n",
                "    _ { false }\n",
                "}\n",
                "```"
            )
        },
        False => {
            name: "false",
            kind: "literal",
            doc: concat!(
                "Boolean false literal.\n\n",
                "## Examples:\n\n",
                "```garden\n",
                "let done = false\n",
                "\n",
                "let i = 10\n",
                "let limit = 10\n",
                "let exhausted = match {\n",
                "    i < limit { false }\n",
                "    _ { true }\n",
                "}\n",
                "```"
            )
        },
    }
    types {
        Str => {
            name: "Str",
            doc: concat!(
                "A UTF-8 string value.\n\n",
                "## Examples:\n\n",
                "```garden\n",
                "let name = \"garden\"\n",
                "\n",
                "import \"str\"\n",
                "\n",
                "let name = \"garden\"\n",
                "let greeting = str.concat(\"hello \" name)\n",
                "```"
            )
        },
        Int => {
            name: "Int",
            doc: concat!(
                "A signed 64-bit integer value.\n\n",
                "## Examples:\n\n",
                "```garden\n",
                "let attempts = 3\n",
                "\n",
                "let n = 11\n",
                "let next = match {\n",
                "    n % 2 == 0 { n / 2 }\n",
                "    _ { n * 3 + 1 }\n",
                "}\n",
                "```"
            )
        },
        Double => {
            name: "Double",
            doc: concat!(
                "A 64-bit floating point value.\n\n",
                "## Examples:\n\n",
                "```garden\n",
                "let scale = 0.5\n",
                "\n",
                "let x = -0.75\n",
                "let y = 0.25\n",
                "let magnitude2 = x*x + y*y\n",
                "```"
            )
        },
        Bool => {
            name: "Bool",
            doc: concat!(
                "A boolean value, either true or false.\n\n",
                "## Examples:\n\n",
                "```garden\n",
                "let ready = true\n",
                "\n",
                "let i = 4\n",
                "let in_range = match {\n",
                "    i < 0 { false }\n",
                "    i > 10 { false }\n",
                "    _ { true }\n",
                "}\n",
                "```"
            )
        },
        Void => {
            name: "Void",
            doc: concat!(
                "The empty return type used by expressions that do not produce a value.\n\n",
                "## Examples:\n\n",
                "```garden\n",
                "fn noop() Void {}\n",
                "\n",
                "import \"io\"\n",
                "\n",
                "fn log(msg:Str) Void {\n",
                "    io.println(msg)\n",
                "}\n",
                "```"
            )
        },
        Result => {
            name: "Result",
            doc: concat!(
                "A type that represents either success (Ok(T)) or hold the cause of failure (Err(E)). \n\n",
                "If E is omitted, it is considered to be Void\n",
                "## Examples:\n\n",
                "```garden\n",
                "fn fallible() Result<Str Str> {}\n",
                "let good_result = Ok(10)",
                "let bad_result = Err(10)",
                "```"
            )
        },
        Array => {
            name: "Array",
            doc: concat!(
                "A sequence of values that all have the same type.\n\n",
                "## Examples:\n\n",
                "```garden\n",
                "let values = [1 2 3] as Array<Int>\n",
                "```"
            )
        },
        Foreign => {
            name: "Foreign",
            doc: concat!(
                "An opaque value owned by an embedded Rust package. Purple Garden can pass it back to the package that created it, but cannot inspect its fields.\n\n",
                "## Examples:\n\n",
                "```garden\n",
                "extern \"counter\" {\n",
                "    fn new(value: Int) Foreign<Counter>\n",
                "    fn increment(counter: Foreign<Counter>) Int\n",
                "}\n",
                "\n",
                "import \"counter\"\n",
                "let c = counter.new(0)\n",
                "counter.increment(c)\n",
                "```"
            )
        },
        Record => {
            name: "Record",
            doc: concat!(
                "```garden\n",
                "import \"io\"\n",
                "\n",
                "#! inferred as Record<name:Str age:Int job:Record<name:Str since:Int>>\n",
                "let user = {\n",
                "    name: \"teo\"\n",
                "    age: 23\n",
                "    job: { \n",
                "        name: \"Software engineer\"\n",
                "        since: 2021\n",
                "    }\n",
                "}\n",
                "\n",
                "\n",
                "io.println(user.name)\n",
                "io.println(user.age)\n",
                "io.println(user.job.name)\n",
                "io.println(user.job.since)\n",
                "```"
            )
        },
    }
}

#[derive(Debug, Clone, Copy, Eq)]
pub struct Token<'t> {
    /// Byte offset into the source where this token starts. Line/column
    /// numbers are computed lazily on the diagnostic render path.
    pub start: u32,
    /// Byte length of the whole lexeme (strings include both quotes, doc comments include `#!`).
    pub len: u32,
    pub t: Type,
    _src: PhantomData<&'t [u8]>,
}

const _: () = assert!(size_of::<Token>() == 12);

impl<'t> Token<'t> {
    #[must_use]
    pub const fn new(start: u32, len: u32, t: Type) -> Self {
        Self {
            start,
            len,
            t,
            _src: PhantomData,
        }
    }

    #[must_use]
    pub fn text(&self, src: &'t [u8]) -> &'t str {
        let start = self.start as usize;
        let lexeme = &src[start..start + self.len as usize];
        let bytes = match self.t {
            Type::S => &lexeme[1..lexeme.len() - 1],
            Type::Doc => {
                let body = &lexeme[2..];
                body.strip_prefix(b" ").unwrap_or(body)
            }
            _ => lexeme,
        };
        // SAFETY: the lexer only emits tokens over bytes it validated: identifiers and
        // numbers are ASCII, strings and doc comments are checked with `from_utf8`.
        unsafe { str::from_utf8_unchecked(bytes) }
    }

    /// The lexeme for literals, identifiers and doc comments, the kind's fixed name otherwise
    #[must_use]
    pub fn as_str(&self, src: &'t [u8]) -> &'t str {
        match self.t {
            Type::S | Type::D | Type::I | Type::Ident | Type::Doc => self.text(src),
            t => t.as_str(),
        }
    }

    /// For diagnostics: `Ident("foo")`, `I("5")`, `Let`
    #[must_use]
    pub fn debug(&self, src: &'t [u8]) -> String {
        match self.t {
            Type::S | Type::D | Type::I | Type::Ident | Type::Doc => {
                format!("{:?}({:?})", self.t, self.text(src))
            }
            t => format!("{t:?}"),
        }
    }
}

#[cfg(test)]
impl PartialEq for Token<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.t == other.t && self.len == other.len
    }
}

#[cfg(not(test))]
impl PartialEq for Token<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.start == other.start && self.len == other.len && self.t == other.t
    }
}
