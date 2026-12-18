//! Syntax highlighting for the diff and blame views: a small scanner per
//! language family that finds comments, strings, keywords, constants
//! (numbers, `true`, `ALL_CAPS`), function names and type names. No
//! grammars: each language is a little data (comment markers, quote kinds,
//! keywords) and a few switches.
//!
//! Lines are scanned one at a time. What carries over from one line to the
//! next (inside a block comment or a multi-line string) is a `State`, so a
//! file is scanned once for the state at the start of each line
//! (`line_states`), and only the lines on screen are split into tokens
//! (`line`). Positions are byte offsets on char boundaries: the scanner only
//! stops at ASCII characters.

use std::ops::Range;

/// What a piece of text is; everything else keeps the normal text colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token {
    Keyword,
    String,
    Comment,
    /// Numbers, `true`/`false`/`null`, `ALL_CAPS` names, shell variables.
    Constant,
    /// A name followed by `(`, a Rust macro, a decorator.
    Function,
    /// A capitalized name in languages that name types that way.
    Type,
}

/// Where a line starts: in code, inside a block comment, or inside a
/// multi-line string.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Code,
    /// Inside a block comment, this many deep (more than one only where they nest).
    Comment(u8),
    /// Inside the language's quote number `n`.
    Quote(u8),
    /// Inside a Rust raw string closed by `"` and this many `#`.
    RawString(u8),
}

/// A highlighted piece of a line.
pub type Span = (Range<usize>, Token);

#[derive(Debug)]
struct Quote {
    open: &'static str,
    close: &'static str,
    /// A backslash escapes the next character.
    escape: bool,
    /// The string can go on past the end of the line.
    multiline: bool,
}

const fn q(open: &'static str, close: &'static str, escape: bool, multiline: bool) -> Quote {
    Quote { open, close, escape, multiline }
}

/// What comes before `=` or `:` at the start of a line is a key.
#[derive(Debug, PartialEq, Eq)]
enum Keys {
    None,
    /// `key: value` (YAML, CSS) and `"key": value` (JSON).
    Colon,
    /// `key = value` (TOML, INI).
    Equals,
}

#[derive(Debug)]
pub struct Language {
    /// Tells the languages apart below and in the tests.
    #[cfg_attr(not(test), allow(dead_code))]
    pub name: &'static str,
    line_comments: &'static [&'static str],
    block_comment: Option<(&'static str, &'static str)>,
    /// A block comment inside one does not end it (Rust, Swift, Haskell).
    nested_comments: bool,
    /// Longer openings first (`"""` before `"`).
    quotes: &'static [Quote],
    keywords: &'static [&'static str],
    constants: &'static [&'static str],
    ignore_case: bool,
    /// `Capitalized` names are types.
    capital_types: bool,
    /// `ALL_CAPS` names are constants.
    caps_constants: bool,
    /// `#` starts a comment only at the start or after a space (shell, YAML).
    hash_needs_space: bool,
    /// `$name`, `${…}`, `$(…)` are variables.
    dollar_vars: bool,
    /// `#include` and the like at the start of a line.
    preprocessor: bool,
    /// Rust: lifetimes and chars, raw strings, `name!` macros.
    rust: bool,
    /// Letters that may stand right before a quote (`f"…"`, `b"…"`).
    string_prefixes: &'static str,
    keys: Keys,
    /// `[section]` lines.
    sections: bool,
    /// `<tag attribute="…">`.
    markup: bool,
    /// Markdown: `#` lines are headings, and words and numbers are prose
    /// (no colour).
    headings: bool,
    /// Names can contain `-` (CSS properties, YAML keys).
    dash_words: bool,
}

/// Each language is one `static`: the same one is the same language.
impl PartialEq for Language {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

impl Eq for Language {}

const BASE: Language = Language {
    name: "",
    line_comments: &[],
    block_comment: None,
    nested_comments: false,
    quotes: &[],
    keywords: &[],
    constants: &[],
    ignore_case: false,
    capital_types: false,
    caps_constants: true,
    hash_needs_space: false,
    dollar_vars: false,
    preprocessor: false,
    rust: false,
    string_prefixes: "",
    keys: Keys::None,
    sections: false,
    markup: false,
    headings: false,
    dash_words: false,
};

const C_COMMENTS: Option<(&str, &str)> = Some(("/*", "*/"));
const DQ: Quote = q("\"", "\"", true, false);
const SQ: Quote = q("'", "'", true, false);
const TRUE_FALSE_NULL: &[&str] = &["true", "false", "null"];

static RUST: Language = Language {
    name: "Rust",
    line_comments: &["//"],
    block_comment: C_COMMENTS,
    nested_comments: true,
    quotes: &[q("\"", "\"", true, true)],
    keywords: &[
        "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern", "fn", "for", "if", "impl", "in", "let",
        "loop", "match", "mod", "move", "mut", "pub", "ref", "return", "static", "struct", "super", "trait", "type", "union", "unsafe", "use",
        "where", "while", "yield",
    ],
    constants: &["true", "false", "self"],
    capital_types: true,
    rust: true,
    string_prefixes: "b",
    ..BASE
};

static C: Language = Language {
    name: "C/C++",
    line_comments: &["//"],
    block_comment: C_COMMENTS,
    quotes: &[DQ, SQ],
    keywords: &[
        "auto", "bool", "break", "case", "catch", "char", "class", "const", "constexpr", "continue", "default", "delete", "do", "double", "else",
        "enum", "explicit", "extern", "final", "float", "for", "friend", "goto", "if", "inline", "int", "long", "mutable", "namespace", "new",
        "noexcept", "operator", "override", "private", "protected", "public", "register", "return", "short", "signed", "sizeof", "static",
        "struct", "switch", "template", "this", "throw", "try", "typedef", "typename", "union", "unsigned", "using", "virtual", "void",
        "volatile", "while",
    ],
    constants: &["true", "false", "NULL", "nullptr"],
    preprocessor: true,
    ..BASE
};

static CSHARP: Language = Language {
    name: "C#",
    line_comments: &["//"],
    block_comment: C_COMMENTS,
    quotes: &[DQ, SQ],
    keywords: &[
        "abstract", "as", "async", "await", "base", "bool", "break", "byte", "case", "catch", "char", "class", "const", "continue", "decimal",
        "default", "delegate", "do", "double", "else", "enum", "event", "explicit", "extern", "finally", "fixed", "float", "for", "foreach",
        "get", "goto", "if", "implicit", "in", "init", "int", "interface", "internal", "is", "lock", "long", "namespace", "new", "object",
        "operator", "out", "override", "params", "partial", "private", "protected", "public", "readonly", "record", "ref", "return", "sealed",
        "set", "short", "static", "string", "struct", "switch", "this", "throw", "try", "typeof", "uint", "ulong", "using", "var", "virtual",
        "void", "when", "where", "while", "yield",
    ],
    constants: TRUE_FALSE_NULL,
    capital_types: true,
    preprocessor: true,
    ..BASE
};

static JAVA: Language = Language {
    name: "Java",
    line_comments: &["//"],
    block_comment: C_COMMENTS,
    quotes: &[q("\"\"\"", "\"\"\"", true, true), DQ, SQ],
    keywords: &[
        "abstract", "assert", "boolean", "break", "byte", "case", "catch", "char", "class", "const", "continue", "default", "do", "double", "else",
        "enum", "extends", "final", "finally", "float", "for", "if", "implements", "import", "instanceof", "int", "interface", "long", "native",
        "new", "package", "permits", "private", "protected", "public", "record", "return", "sealed", "short", "static", "super", "switch",
        "synchronized", "this", "throw", "throws", "transient", "try", "var", "void", "volatile", "while", "yield",
    ],
    constants: TRUE_FALSE_NULL,
    capital_types: true,
    ..BASE
};

static KOTLIN: Language = Language {
    name: "Kotlin",
    line_comments: &["//"],
    block_comment: C_COMMENTS,
    nested_comments: true,
    quotes: &[q("\"\"\"", "\"\"\"", false, true), DQ, SQ],
    keywords: &[
        "abstract", "annotation", "as", "break", "by", "catch", "class", "companion", "const", "constructor", "continue", "data", "do", "else",
        "enum", "external", "final", "finally", "for", "fun", "get", "if", "import", "in", "init", "inline", "inner", "interface", "internal",
        "is", "lateinit", "object", "open", "operator", "out", "override", "package", "private", "protected", "public", "return", "sealed",
        "set", "super", "suspend", "this", "throw", "try", "typealias", "val", "var", "vararg", "when", "where", "while",
    ],
    constants: TRUE_FALSE_NULL,
    capital_types: true,
    ..BASE
};

static SWIFT: Language = Language {
    name: "Swift",
    line_comments: &["//"],
    block_comment: C_COMMENTS,
    nested_comments: true,
    quotes: &[q("\"\"\"", "\"\"\"", true, true), DQ],
    keywords: &[
        "any", "as", "associatedtype", "async", "await", "break", "case", "catch", "class", "continue", "default", "defer", "deinit", "do",
        "else", "enum", "extension", "fallthrough", "fileprivate", "for", "func", "guard", "if", "import", "in", "init", "inout", "internal",
        "is", "let", "open", "operator", "private", "protocol", "public", "repeat", "rethrows", "return", "some", "static", "struct",
        "subscript", "super", "switch", "throw", "throws", "try", "typealias", "var", "where", "while",
    ],
    constants: &["true", "false", "nil", "self"],
    capital_types: true,
    ..BASE
};

static DART: Language = Language {
    name: "Dart",
    line_comments: &["//"],
    block_comment: C_COMMENTS,
    nested_comments: true,
    quotes: &[q("\"\"\"", "\"\"\"", true, true), q("'''", "'''", true, true), DQ, SQ],
    keywords: &[
        "abstract", "as", "assert", "async", "await", "base", "break", "case", "catch", "class", "const", "continue", "covariant", "default",
        "deferred", "do", "dynamic", "else", "enum", "export", "extends", "extension", "external", "factory", "final", "finally", "for", "get",
        "hide", "if", "implements", "import", "in", "interface", "is", "late", "library", "mixin", "new", "on", "operator", "part", "required",
        "rethrow", "return", "sealed", "set", "show", "static", "super", "switch", "sync", "this", "throw", "try", "typedef", "var", "void",
        "when", "while", "with", "yield",
    ],
    constants: TRUE_FALSE_NULL,
    capital_types: true,
    string_prefixes: "r",
    ..BASE
};

static ZIG: Language = Language {
    name: "Zig",
    line_comments: &["//"],
    // `\\` starts a line of a multi-line string, which runs to the end of the line.
    quotes: &[q("\\\\", "\n", false, false), DQ, SQ],
    keywords: &[
        "addrspace", "align", "allowzero", "and", "anyframe", "anytype", "asm", "async", "await", "break", "callconv", "catch", "comptime",
        "const", "continue", "defer", "else", "enum", "errdefer", "error", "export", "extern", "fn", "for", "if", "inline", "linksection",
        "noalias", "noinline", "nosuspend", "opaque", "or", "orelse", "packed", "pub", "resume", "return", "struct", "suspend", "switch", "test",
        "threadlocal", "try", "union", "unreachable", "usingnamespace", "var", "volatile", "while",
    ],
    constants: &["true", "false", "null", "undefined"],
    capital_types: true,
    ..BASE
};

static ELIXIR: Language = Language {
    name: "Elixir",
    line_comments: &["#"],
    quotes: &[q("\"\"\"", "\"\"\"", true, true), q("'''", "'''", true, true), q("\"", "\"", true, true), SQ],
    keywords: &[
        "after", "alias", "and", "case", "catch", "cond", "def", "defdelegate", "defexception", "defguard", "defimpl", "defmacro", "defmacrop",
        "defmodule", "defp", "defprotocol", "defstruct", "do", "else", "end", "fn", "for", "if", "import", "in", "not", "or", "quote", "raise",
        "receive", "require", "rescue", "reraise", "super", "throw", "try", "unless", "unquote", "use", "when", "with",
    ],
    constants: &["true", "false", "nil"],
    capital_types: true,
    ..BASE
};

static HASKELL: Language = Language {
    name: "Haskell",
    line_comments: &["--"],
    block_comment: Some(("{-", "-}")),
    nested_comments: true,
    // Not `'`: it is also a letter of names (`foldl'`).
    quotes: &[DQ],
    keywords: &[
        "as", "case", "class", "data", "default", "deriving", "do", "else", "family", "forall", "foreign", "hiding", "if", "import", "in",
        "infix", "infixl", "infixr", "instance", "let", "mdo", "module", "newtype", "of", "proc", "qualified", "rec", "then", "type", "where",
    ],
    constants: &["True", "False"],
    capital_types: true,
    caps_constants: false,
    ..BASE
};

static GO: Language = Language {
    name: "Go",
    line_comments: &["//"],
    block_comment: C_COMMENTS,
    quotes: &[DQ, SQ, q("`", "`", false, true)],
    keywords: &[
        "break", "case", "chan", "const", "continue", "default", "defer", "else", "fallthrough", "for", "func", "go", "goto", "if", "import",
        "interface", "map", "package", "range", "return", "select", "struct", "switch", "type", "var",
    ],
    constants: &["true", "false", "nil", "iota"],
    ..BASE
};

static JS: Language = Language {
    name: "JavaScript/TypeScript",
    line_comments: &["//"],
    block_comment: C_COMMENTS,
    quotes: &[DQ, SQ, q("`", "`", true, true)],
    keywords: &[
        "abstract", "as", "async", "await", "break", "case", "catch", "class", "const", "continue", "debugger", "declare", "default", "delete",
        "do", "else", "enum", "export", "extends", "finally", "for", "from", "function", "get", "if", "implements", "import", "in", "infer",
        "instanceof", "interface", "is", "keyof", "let", "namespace", "new", "of", "private", "protected", "public", "readonly", "return",
        "satisfies", "set", "static", "super", "switch", "this", "throw", "try", "type", "typeof", "var", "void", "while", "with", "yield",
    ],
    constants: &["true", "false", "null", "undefined", "NaN", "Infinity"],
    capital_types: true,
    ..BASE
};

static PYTHON: Language = Language {
    name: "Python",
    line_comments: &["#"],
    quotes: &[q("\"\"\"", "\"\"\"", true, true), q("'''", "'''", true, true), DQ, SQ],
    keywords: &[
        "and", "as", "assert", "async", "await", "break", "case", "class", "continue", "def", "del", "elif", "else", "except", "finally", "for",
        "from", "global", "if", "import", "in", "is", "lambda", "match", "nonlocal", "not", "or", "pass", "raise", "return", "try", "while",
        "with", "yield",
    ],
    constants: &["True", "False", "None", "self", "cls"],
    capital_types: true,
    string_prefixes: "rRbBfFuU",
    ..BASE
};

static RUBY: Language = Language {
    name: "Ruby",
    line_comments: &["#"],
    quotes: &[q("\"", "\"", true, true), q("'", "'", true, true), q("`", "`", true, true)],
    keywords: &[
        "alias", "and", "begin", "break", "case", "class", "def", "do", "else", "elsif", "end", "ensure", "for", "if", "in", "module", "next",
        "not", "or", "redo", "rescue", "retry", "return", "super", "then", "undef", "unless", "until", "when", "while", "yield",
    ],
    constants: &["true", "false", "nil", "self"],
    capital_types: true,
    ..BASE
};

static PHP: Language = Language {
    name: "PHP",
    line_comments: &["//", "#"],
    block_comment: C_COMMENTS,
    quotes: &[q("\"", "\"", true, true), q("'", "'", true, true)],
    keywords: &[
        "abstract", "and", "array", "as", "break", "case", "catch", "class", "clone", "const", "continue", "declare", "default", "do", "echo",
        "else", "elseif", "empty", "enum", "extends", "final", "finally", "fn", "for", "foreach", "function", "global", "if", "implements",
        "include", "include_once", "instanceof", "interface", "isset", "match", "namespace", "new", "or", "print", "private", "protected",
        "public", "readonly", "require", "require_once", "return", "static", "switch", "throw", "trait", "try", "unset", "use", "var",
        "while", "yield",
    ],
    constants: TRUE_FALSE_NULL,
    capital_types: true,
    dollar_vars: true,
    ..BASE
};

static SHELL: Language = Language {
    name: "Shell",
    line_comments: &["#"],
    quotes: &[q("\"", "\"", true, true), q("'", "'", false, true), q("`", "`", true, true)],
    keywords: &[
        "alias", "break", "case", "continue", "declare", "do", "done", "elif", "else", "esac", "exit", "export", "fi", "for", "function", "if",
        "in", "local", "readonly", "return", "select", "shift", "source", "then", "time", "unset", "until", "while",
    ],
    constants: &["true", "false"],
    hash_needs_space: true,
    dollar_vars: true,
    ..BASE
};

static POWERSHELL: Language = Language {
    name: "PowerShell",
    line_comments: &["#"],
    block_comment: Some(("<#", "#>")),
    quotes: &[q("\"", "\"", false, true), q("'", "'", false, true)],
    keywords: &[
        "begin", "break", "catch", "class", "continue", "data", "do", "dynamicparam", "else", "elseif", "end", "exit", "filter", "finally",
        "for", "foreach", "function", "if", "in", "param", "process", "return", "switch", "throw", "trap", "try", "until", "using", "while",
    ],
    ignore_case: true,
    caps_constants: false,
    dollar_vars: true,
    ..BASE
};

static SQL: Language = Language {
    name: "SQL",
    line_comments: &["--"],
    block_comment: C_COMMENTS,
    quotes: &[q("'", "'", false, true), DQ],
    keywords: &[
        "add", "all", "alter", "and", "as", "asc", "begin", "between", "by", "case", "cast", "check", "commit", "constraint", "create",
        "database", "default", "delete", "desc", "distinct", "drop", "else", "end", "exists", "foreign", "from", "full", "function", "grant",
        "group", "having", "if", "in", "index", "inner", "insert", "into", "is", "join", "key", "left", "like", "limit", "not", "offset", "on",
        "or", "order", "outer", "primary", "procedure", "references", "returning", "revoke", "right", "rollback", "schema", "select", "set",
        "table", "then", "transaction", "trigger", "union", "unique", "update", "using", "values", "view", "when", "where", "with",
    ],
    constants: TRUE_FALSE_NULL,
    ignore_case: true,
    caps_constants: false,
    ..BASE
};

static LUA: Language = Language {
    name: "Lua",
    // The block comment `--[[` is tried before the line comment `--`.
    line_comments: &["--"],
    block_comment: Some(("--[[", "]]")),
    quotes: &[q("[[", "]]", false, true), DQ, SQ],
    keywords: &[
        "and", "break", "do", "else", "elseif", "end", "for", "function", "goto", "if", "in", "local", "not", "or", "repeat", "return", "then",
        "until", "while",
    ],
    constants: &["true", "false", "nil"],
    ..BASE
};

static TOML: Language = Language {
    name: "TOML",
    line_comments: &["#"],
    quotes: &[q("\"\"\"", "\"\"\"", true, true), q("'''", "'''", false, true), DQ, q("'", "'", false, false)],
    constants: &["true", "false"],
    keys: Keys::Equals,
    sections: true,
    dash_words: true,
    ..BASE
};

static INI: Language = Language {
    name: "INI",
    line_comments: &[";", "#"],
    quotes: &[DQ],
    constants: &["true", "false", "yes", "no"],
    keys: Keys::Equals,
    sections: true,
    dash_words: true,
    ..BASE
};

static YAML: Language = Language {
    name: "YAML",
    line_comments: &["#"],
    quotes: &[DQ, q("'", "'", false, false)],
    constants: &["true", "false", "null", "yes", "no", "on", "off"],
    hash_needs_space: true,
    keys: Keys::Colon,
    dash_words: true,
    ..BASE
};

static JSON: Language = Language {
    name: "JSON",
    line_comments: &["//"],
    block_comment: C_COMMENTS,
    quotes: &[DQ],
    constants: TRUE_FALSE_NULL,
    keys: Keys::Colon,
    ..BASE
};

static MARKUP: Language = Language {
    name: "HTML/XML",
    block_comment: Some(("<!--", "-->")),
    quotes: &[q("\"", "\"", false, false)],
    caps_constants: false,
    markup: true,
    dash_words: true,
    ..BASE
};

static CSS: Language = Language {
    name: "CSS",
    line_comments: &["//"],
    block_comment: C_COMMENTS,
    quotes: &[DQ, SQ],
    keywords: &["important"],
    keys: Keys::Colon,
    dash_words: true,
    ..BASE
};

static MARKDOWN: Language = Language {
    name: "Markdown",
    block_comment: Some(("<!--", "-->")),
    quotes: &[q("```", "```", false, true), q("`", "`", false, false)],
    caps_constants: false,
    headings: true,
    ..BASE
};

static DOCKERFILE: Language = Language {
    name: "Dockerfile",
    line_comments: &["#"],
    quotes: &[DQ, SQ],
    keywords: &[
        "add", "arg", "as", "cmd", "copy", "entrypoint", "env", "expose", "from", "healthcheck", "label", "maintainer", "onbuild", "run",
        "shell", "stopsignal", "user", "volume", "workdir",
    ],
    ignore_case: true,
    caps_constants: false,
    hash_needs_space: true,
    dollar_vars: true,
    ..BASE
};

static MAKEFILE: Language = Language {
    name: "Makefile",
    line_comments: &["#"],
    quotes: &[DQ, SQ],
    keywords: &["define", "else", "endef", "endif", "export", "ifdef", "ifeq", "ifndef", "ifneq", "include", "override"],
    dollar_vars: true,
    ..BASE
};

/// The language of a file, from its name or extension.
pub fn language(path: &str) -> Option<&'static Language> {
    let name = path.rsplit(['/', '\\']).next()?.to_ascii_lowercase();
    let by_name = match name.as_str() {
        "makefile" | "gnumakefile" => Some(&MAKEFILE),
        "dockerfile" | "containerfile" => Some(&DOCKERFILE),
        "gemfile" | "rakefile" => Some(&RUBY),
        ".bashrc" | ".bash_profile" | ".zshrc" | ".zprofile" | ".profile" => Some(&SHELL),
        ".gitconfig" | ".gitmodules" | ".editorconfig" => Some(&INI),
        "cargo.lock" => Some(&TOML),
        _ => None,
    };
    if by_name.is_some() {
        return by_name;
    }
    let (_, ext) = name.rsplit_once('.')?;
    Some(match ext {
        "rs" => &RUST,
        "c" | "h" | "cc" | "cpp" | "cxx" | "c++" | "hh" | "hpp" | "hxx" | "ino" | "m" | "mm" => &C,
        "cs" => &CSHARP,
        "java" | "groovy" | "gradle" | "scala" => &JAVA,
        "kt" | "kts" => &KOTLIN,
        "swift" => &SWIFT,
        "dart" => &DART,
        "zig" | "zon" => &ZIG,
        "ex" | "exs" => &ELIXIR,
        "hs" => &HASKELL,
        "go" => &GO,
        "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts" => &JS,
        "py" | "pyi" | "pyw" => &PYTHON,
        "rb" | "rake" | "gemspec" => &RUBY,
        "php" => &PHP,
        "sh" | "bash" | "zsh" | "fish" | "ksh" => &SHELL,
        "ps1" | "psm1" | "psd1" => &POWERSHELL,
        "sql" => &SQL,
        "lua" => &LUA,
        "toml" => &TOML,
        "ini" | "cfg" | "conf" | "properties" | "gitconfig" => &INI,
        "yml" | "yaml" => &YAML,
        "json" | "jsonc" | "json5" => &JSON,
        "html" | "htm" | "xml" | "svg" | "xaml" | "plist" | "csproj" | "vue" | "svelte" => &MARKUP,
        "css" | "scss" | "sass" | "less" => &CSS,
        "md" | "markdown" => &MARKDOWN,
        "dockerfile" => &DOCKERFILE,
        "mk" => &MAKEFILE,
        _ => return None,
    })
}

/// The state at the start of each line of a file.
pub fn line_states<S: AsRef<str>>(lang: &Language, lines: impl IntoIterator<Item = S>) -> Vec<State> {
    let mut state = State::Code;
    lines
        .into_iter()
        .map(|text| {
            let start = state;
            // Only the state is needed: no spans, no keyword lookups.
            state = Scanner { lang, b: text.as_ref().as_bytes(), spans: Vec::new(), keep: false }.run(state).1;
            start
        })
        .collect()
}

/// The highlighted pieces of one line that starts in `state`, and the state
/// the next line starts in.
pub fn line(lang: &Language, text: &str, state: State) -> (Vec<Span>, State) {
    Scanner { lang, b: text.as_bytes(), spans: Vec::new(), keep: true }.run(state)
}

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Byte offset of `needle` in `b` at or after `from`.
fn find(b: &[u8], from: usize, needle: &str) -> Option<usize> {
    let needle = needle.as_bytes();
    (from..=b.len().saturating_sub(needle.len())).find(|&i| b[i..].starts_with(needle))
}

struct Scanner<'a> {
    lang: &'a Language,
    b: &'a [u8],
    spans: Vec<Span>,
    /// Collect the spans; `false` when only the end state is wanted.
    keep: bool,
}

impl Scanner<'_> {
    fn push(&mut self, range: Range<usize>, token: Token) {
        if self.keep && !range.is_empty() {
            self.spans.push((range, token));
        }
    }

    /// Only spaces before `i` on the line.
    fn line_start(&self, i: usize) -> bool {
        self.b[..i].iter().all(|c| c.is_ascii_whitespace())
    }

    /// The first non-space byte at or after `i`.
    fn next_non_space(&self, i: usize) -> Option<u8> {
        self.b[i..].iter().copied().find(|c| !c.is_ascii_whitespace())
    }

    /// End of a word starting at `i`.
    fn word_end(&self, i: usize) -> usize {
        let dash = self.lang.dash_words;
        let mut end = i;
        while end < self.b.len() && (is_word_byte(self.b[end]) || (dash && self.b[end] == b'-' && end > i)) {
            end += 1;
        }
        end
    }

    /// End (past the closing quote) of the quote whose text starts at `i`.
    fn quote_end(&self, i: usize, quote: &Quote) -> Option<usize> {
        let mut i = i;
        while i < self.b.len() {
            if quote.escape && self.b[i] == b'\\' {
                i += 2;
            } else if self.b[i..].starts_with(quote.close.as_bytes()) {
                return Some(i + quote.close.len());
            } else {
                i += 1;
            }
        }
        None
    }

    /// Where a block comment that is `depth` deep at `from` ends (past its
    /// close), or how deep it still is at the end of the line.
    fn comment_end(&self, from: usize, depth: u8) -> Result<usize, u8> {
        let Some((open, close)) = self.lang.block_comment else { return Ok(from) };
        let (mut i, mut depth) = (from, depth);
        while i < self.b.len() {
            let rest = &self.b[i..];
            if rest.starts_with(close.as_bytes()) {
                i += close.len();
                depth -= 1;
                if depth == 0 {
                    return Ok(i);
                }
            } else if self.lang.nested_comments && rest.starts_with(open.as_bytes()) {
                i += open.len();
                depth = depth.saturating_add(1);
            } else {
                i += 1;
            }
        }
        Err(depth)
    }

    /// End of a Rust raw string's text from `i`, closed by `"` and `hashes` `#`.
    fn raw_end(&self, i: usize, hashes: u8) -> Option<usize> {
        let mut close = String::from("\"");
        close.extend(std::iter::repeat_n('#', hashes as usize));
        find(self.b, i, &close).map(|p| p + close.len())
    }

    fn run(mut self, state: State) -> (Vec<Span>, State) {
        let len = self.b.len();
        // Finish what the previous line left open.
        let mut i = match state {
            State::Code => 0,
            State::Comment(depth) => match self.comment_end(0, depth) {
                Ok(end) => {
                    self.push(0..end, Token::Comment);
                    end
                }
                Err(depth) => {
                    self.push(0..len, Token::Comment);
                    return (self.spans, State::Comment(depth));
                }
            },
            State::Quote(n) => match self.lang.quotes.get(n as usize) {
                Some(quote) => match self.quote_end(0, quote) {
                    Some(end) => {
                        self.push(0..end, Token::String);
                        end
                    }
                    None => {
                        self.push(0..len, Token::String);
                        return (self.spans, state);
                    }
                },
                None => 0,
            },
            State::RawString(hashes) => match self.raw_end(0, hashes) {
                Some(end) => {
                    self.push(0..end, Token::String);
                    end
                }
                None => {
                    self.push(0..len, Token::String);
                    return (self.spans, state);
                }
            },
        };

        let lang = self.lang;
        // Where a string's prefix (`f` of `f"…"`) started.
        let mut prefix_start = None;
        while i < len {
            let c = self.b[i];
            // Nothing starts with a space: skip them before the checks below.
            if c == b' ' || c == b'\t' {
                prefix_start = None;
                i += 1;
                continue;
            }
            let rest = &self.b[i..];

            if lang.headings && c == b'#' && self.line_start(i) {
                self.push(i..len, Token::Keyword);
                break;
            }
            if lang.sections && c == b'[' && self.line_start(i) {
                let end = find(self.b, i, "]").map_or(len, |p| p + 1);
                self.push(i..end, Token::Type);
                i = end;
                continue;
            }
            if let Some((open, _)) = lang.block_comment
                && rest.starts_with(open.as_bytes())
            {
                match self.comment_end(i + open.len(), 1) {
                    Ok(end) => {
                        self.push(i..end, Token::Comment);
                        i = end;
                        continue;
                    }
                    Err(depth) => {
                        self.push(i..len, Token::Comment);
                        return (self.spans, State::Comment(depth));
                    }
                }
            }
            let comment = lang.line_comments.iter().any(|lc| {
                rest.starts_with(lc.as_bytes()) && !(lang.hash_needs_space && *lc == "#" && i > 0 && !self.b[i - 1].is_ascii_whitespace())
            });
            if comment {
                self.push(i..len, Token::Comment);
                break;
            }
            if lang.preprocessor && c == b'#' && self.line_start(i) {
                let mut end = i + 1;
                while end < len && self.b[end] == b' ' {
                    end += 1;
                }
                let end = self.word_end(end);
                self.push(i..end, Token::Keyword);
                i = end;
                continue;
            }
            if lang.rust && c == b'\'' {
                i = self.rust_quote(i);
                continue;
            }
            if let Some(n) = lang.quotes.iter().position(|quote| rest.starts_with(quote.open.as_bytes())) {
                let quote = &lang.quotes[n];
                let start = prefix_start.take().unwrap_or(i);
                match self.quote_end(i + quote.open.len(), quote) {
                    Some(end) => {
                        let key = lang.keys == Keys::Colon && self.next_non_space(end) == Some(b':');
                        self.push(start..end, if key { Token::Keyword } else { Token::String });
                        i = end;
                    }
                    None => {
                        self.push(start..len, Token::String);
                        if quote.multiline {
                            return (self.spans, State::Quote(n as u8));
                        }
                        break;
                    }
                }
                continue;
            }
            prefix_start = None;
            if lang.dollar_vars && c == b'$' && i + 1 < len {
                let end = match self.b[i + 1] {
                    b'{' => find(self.b, i, "}").map_or(len, |p| p + 1),
                    b'(' => find(self.b, i, ")").map_or(len, |p| p + 1),
                    n if is_word_byte(n) => self.word_end(i + 1),
                    n if n.is_ascii_punctuation() && n != b'"' && n != b'\'' => i + 2,
                    _ => i + 1,
                };
                self.push(i..end, Token::Constant);
                i = end;
                continue;
            }
            if c == b'@' && !lang.markup && i + 1 < len && self.b[i + 1].is_ascii_alphabetic() {
                let end = self.word_end(i + 1);
                self.push(i..end, Token::Function);
                i = end;
                continue;
            }
            if lang.markup && c == b'<' {
                let mut start = i + 1;
                if start < len && (self.b[start] == b'/' || self.b[start] == b'?' || self.b[start] == b'!') {
                    start += 1;
                }
                if start < len && self.b[start].is_ascii_alphabetic() {
                    let mut end = self.word_end(start);
                    // Namespaced tags: `<w:body>`.
                    while end < len && self.b[end] == b':' && end + 1 < len && is_word_byte(self.b[end + 1]) {
                        end = self.word_end(end + 1);
                    }
                    self.push(start..end, Token::Keyword);
                    i = end;
                    continue;
                }
            }
            if lang.headings && is_word_byte(c) {
                i = self.word_end(i);
                continue;
            }
            if c.is_ascii_digit() {
                let mut end = i + 1;
                while end < len && (is_word_byte(self.b[end]) || self.b[end] == b'.' && end + 1 < len && self.b[end + 1].is_ascii_digit()) {
                    end += 1;
                }
                self.push(i..end, Token::Constant);
                i = end;
                continue;
            }
            if c.is_ascii_alphabetic() || c == b'_' {
                let end = self.word_end(i);
                // A Rust raw string: `r"…"`, `r#"…"#`, `br"…"`.
                if lang.rust && let Some(next) = self.rust_raw(i, end) {
                    match next {
                        Ok(end) => i = end,
                        Err(state) => return (self.spans, state),
                    }
                    continue;
                }
                if end - i <= 2
                    && self.b[i..end].iter().all(|c| lang.string_prefixes.as_bytes().contains(c))
                    && lang.quotes.iter().any(|quote| self.b[end..].starts_with(quote.open.as_bytes()))
                {
                    prefix_start = Some(i);
                    i = end;
                    continue;
                }
                if self.keep
                    && let Some(token) = self.classify(i, end)
                {
                    self.push(i..end, token);
                }
                i = end;
                continue;
            }
            i += 1;
        }
        (self.spans, State::Code)
    }

    /// The token of the word `i..end`, if it gets a colour.
    fn classify(&self, i: usize, end: usize) -> Option<Token> {
        let lang = self.lang;
        let word = std::str::from_utf8(&self.b[i..end]).unwrap_or_default();
        let next = self.next_non_space(end);
        match lang.keys {
            Keys::Equals if self.line_start(i) && next == Some(b'=') => return Some(Token::Keyword),
            // YAML/CSS keys, not `a::b` or URLs.
            Keys::Colon
                if (self.b.get(end) == Some(&b':') || (next == Some(b':') && self.line_start(i)))
                    && self.b.get(end + 1) != Some(&b':')
                    && self.b.get(end + 1) != Some(&b'/') =>
            {
                return Some(Token::Keyword);
            }
            _ => {}
        }
        if lang.markup && next == Some(b'=') {
            return Some(Token::Function);
        }
        let is = |list: &[&str]| {
            if lang.ignore_case { list.iter().any(|k| k.eq_ignore_ascii_case(word)) } else { list.contains(&word) }
        };
        if is(lang.keywords) {
            return Some(Token::Keyword);
        }
        if is(lang.constants) {
            return Some(Token::Constant);
        }
        if lang.rust && self.b.get(end) == Some(&b'!') && self.b.get(end + 1) != Some(&b'=') {
            return Some(Token::Function);
        }
        if next == Some(b'(') {
            return Some(Token::Function);
        }
        let first_upper = word.as_bytes()[0].is_ascii_uppercase();
        if lang.caps_constants && word.len() > 1 && first_upper && !word.bytes().any(|c| c.is_ascii_lowercase()) {
            return Some(Token::Constant);
        }
        if lang.capital_types && first_upper {
            return Some(Token::Type);
        }
        None
    }

    /// A Rust `'`: a char literal (`'a'`, `'\n'`) or a lifetime (`'a`).
    /// Returns where to go on from.
    fn rust_quote(&mut self, i: usize) -> usize {
        let len = self.b.len();
        if self.b.get(i + 1) == Some(&b'\\') {
            let end = find(self.b, i + 3, "'").map_or(len, |p| p + 1);
            self.push(i..end, Token::String);
            return end;
        }
        // One character, possibly several bytes, then `'`.
        let text = std::str::from_utf8(&self.b[i + 1..]).unwrap_or_default();
        if let Some(c) = text.chars().next()
            && self.b.get(i + 1 + c.len_utf8()) == Some(&b'\'')
        {
            let end = i + 2 + c.len_utf8();
            self.push(i..end, Token::String);
            return end;
        }
        if self.b.get(i + 1).is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_') {
            let end = self.word_end(i + 1);
            self.push(i..end, Token::Keyword);
            return end;
        }
        i + 1
    }

    /// A Rust raw string starting with the word `i..end` (`r`, `br`):
    /// `Ok(end)` when it closes on this line, `Err(state)` when it goes on.
    fn rust_raw(&mut self, i: usize, end: usize) -> Option<Result<usize, State>> {
        let word = &self.b[i..end];
        if word != b"r" && word != b"br" {
            return None;
        }
        let mut j = end;
        while j < self.b.len() && self.b[j] == b'#' {
            j += 1;
        }
        if self.b.get(j) != Some(&b'"') {
            return None;
        }
        let hashes = (j - end).min(u8::MAX as usize) as u8;
        Some(match self.raw_end(j + 1, hashes) {
            Some(close) => {
                self.push(i..close, Token::String);
                Ok(close)
            }
            None => {
                self.push(i..self.b.len(), Token::String);
                Err(State::RawString(hashes))
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Token::*;

    /// The coloured pieces of `text` as (piece, token).
    fn tokens(path: &str, text: &str) -> Vec<(std::string::String, Token)> {
        let lang = language(path).unwrap();
        line(lang, text, State::Code).0.into_iter().map(|(r, t)| (text[r].to_string(), t)).collect()
    }

    fn pairs(list: &[(&str, Token)]) -> Vec<(std::string::String, Token)> {
        list.iter().map(|(s, t)| (s.to_string(), *t)).collect()
    }

    #[test]
    fn picks_the_language_by_name_or_extension() {
        assert_eq!(language("src/app.rs").unwrap().name, "Rust");
        assert_eq!(language("web/App.TSX").unwrap().name, "JavaScript/TypeScript");
        assert_eq!(language("build/Makefile").unwrap().name, "Makefile");
        assert_eq!(language("docker\\Dockerfile").unwrap().name, "Dockerfile");
        assert_eq!(language("Cargo.lock").unwrap().name, "TOML");
        assert!(language("README").is_none());
        assert!(language("photo.png").is_none());
    }

    #[test]
    fn rust_line() {
        let got = tokens("a.rs", r#"pub fn main() -> Result<u8> { let s = "a\"b"; println!("{}", 0x1F); } // done"#);
        assert_eq!(
            got,
            pairs(&[
                ("pub", Keyword),
                ("fn", Keyword),
                ("main", Function),
                ("Result", Type),
                ("let", Keyword),
                ("\"a\\\"b\"", String),
                ("println", Function),
                ("\"{}\"", String),
                ("0x1F", Constant),
                ("// done", Comment),
            ])
        );
        assert_eq!(
            tokens("a.rs", "fn f<'a>(c: char) -> &'a str { if c == 'x' || c == '\\n' || c == 'é' { MAX } else { 1.5 } }"),
            // `f` is followed by `<`, not `(`: no colour.
            pairs(&[
                ("fn", Keyword),
                ("'a", Keyword),
                ("'a", Keyword),
                ("if", Keyword),
                ("'x'", String),
                ("'\\n'", String),
                ("'é'", String),
                ("MAX", Constant),
                ("else", Keyword),
                ("1.5", Constant),
            ])
        );
        assert_eq!(tokens("a.rs", r##"let r = r#"x "y" z"#; b"bytes""##), pairs(&[("let", Keyword), ("r#\"x \"y\" z\"#", String), ("b\"bytes\"", String)]));
    }

    #[test]
    fn block_comments_and_strings_carry_over() {
        let rust = language("a.rs").unwrap();
        let lines = ["let a = 1; /* start", "still comment", "end */ let b = \"two", "lines\";", "let c = r#\"raw", "\"# + 1;"];
        let states = line_states(rust, lines);
        assert_eq!(
            states,
            [State::Code, State::Comment(1), State::Comment(1), State::Quote(0), State::Code, State::RawString(1)]
        );
        let (spans, end) = line(rust, lines[2], State::Comment(1));
        assert_eq!(end, State::Quote(0));
        let got: Vec<_> = spans.iter().map(|(r, t)| (&lines[2][r.clone()], *t)).collect();
        assert_eq!(got, [("end */", Comment), ("let", Keyword), ("\"two", String)]);
        let (spans, end) = line(rust, lines[5], State::RawString(1));
        assert_eq!(end, State::Code);
        assert_eq!(spans[0], (0..2, String));

        let py = language("a.py").unwrap();
        let lines = ["def f():", "    \"\"\"Doc", "    more\"\"\"", "    return f'{x}' # note"];
        assert_eq!(line_states(py, lines), [State::Code, State::Code, State::Quote(0), State::Code]);
        let got: Vec<_> = line(py, lines[3], State::Code).0.into_iter().map(|(r, t)| (&lines[3][r], t)).collect();
        assert_eq!(got, [("return", Keyword), ("f'{x}'", String), ("# note", Comment)]);
    }

    #[test]
    fn config_and_markup_languages() {
        assert_eq!(
            tokens("a.toml", r#"[package] # main"#),
            pairs(&[("[package]", Type), ("# main", Comment)])
        );
        assert_eq!(tokens("a.toml", r#"rust-version = "1.85""#), pairs(&[("rust-version", Keyword), ("\"1.85\"", String)]));
        assert_eq!(
            tokens("a.yml", "  max-retries: 3#4 # see https://x.y/#a"),
            pairs(&[("max-retries", Keyword), ("3", Constant), ("4", Constant), ("# see https://x.y/#a", Comment)])
        );
        assert_eq!(tokens("a.json", r#"{"name": "x", "n": 2, "ok": true}"#), pairs(&[
            ("\"name\"", Keyword),
            ("\"x\"", String),
            ("\"n\"", Keyword),
            ("2", Constant),
            ("\"ok\"", Keyword),
            ("true", Constant),
        ]));
        assert_eq!(
            tokens("a.html", r#"<a href="x.html">It's here</a> <!-- note -->"#),
            pairs(&[("a", Keyword), ("href", Function), ("\"x.html\"", String), ("a", Keyword), ("<!-- note -->", Comment)])
        );
        assert_eq!(tokens("a.sql", "SELECT id FROM t WHERE x IS NULL -- why"), pairs(&[
            ("SELECT", Keyword),
            ("FROM", Keyword),
            ("WHERE", Keyword),
            ("IS", Keyword),
            ("NULL", Constant),
            ("-- why", Comment),
        ]));
        assert_eq!(tokens("a.sh", r#"echo a#b "$HOME/${X}" # note"#), pairs(&[("\"$HOME/${X}\"", String), ("# note", Comment)]));
        assert_eq!(tokens("a.md", "## Title `code`"), pairs(&[("## Title `code`", Keyword)]));
        assert_eq!(tokens("a.md", "Uses 151 MB of memory (measured), see `f(x)`."), pairs(&[("`f(x)`", String)]));
        assert_eq!(tokens("a.c", "#include <stdio.h>"), pairs(&[("#include", Keyword)]));
    }

    #[test]
    fn nested_block_comments() {
        let rust = language("a.rs").unwrap();
        let lines = ["/* outer /* inner */ still", "comment */ let x = 1; /* a /* b", "*/ */ fn"];
        assert_eq!(line_states(rust, lines), [State::Code, State::Comment(1), State::Comment(2)]);
        let got: Vec<_> = line(rust, lines[2], State::Comment(2)).0.into_iter().map(|(r, t)| (&lines[2][r], t)).collect();
        assert_eq!(got, [("*/ */", Comment), ("fn", Keyword)]);
        // In C the first `*/` ends it.
        assert_eq!(tokens("a.c", "/* a /* b */ int"), pairs(&[("/* a /* b */", Comment), ("int", Keyword)]));
        assert_eq!(tokens("a.hs", "{- a {- b -} c -} data T = T -- note"), pairs(&[("{- a {- b -} c -}", Comment), ("data", Keyword), ("T", Type), ("T", Type), ("-- note", Comment)]));
    }

    #[test]
    fn more_languages() {
        assert_eq!(language("lib/main.dart").unwrap().name, "Dart");
        assert_eq!(language("build.zig").unwrap().name, "Zig");
        assert_eq!(language("mix.exs").unwrap().name, "Elixir");
        assert_eq!(language("Main.hs").unwrap().name, "Haskell");
        assert_eq!(
            tokens("a.dart", "final name = r'C:\\x'; // why"),
            pairs(&[("final", Keyword), ("r'C:\\x'", String), ("// why", Comment)])
        );
        assert_eq!(
            tokens("a.zig", "const s = \\\\ raw \"text\" here"),
            pairs(&[("const", Keyword), ("\\\\ raw \"text\" here", String)])
        );
        assert_eq!(
            tokens("a.ex", "defmodule Hello do @doc \"x\" # note"),
            pairs(&[("defmodule", Keyword), ("Hello", Type), ("do", Keyword), ("@doc", Function), ("\"x\"", String), ("# note", Comment)])
        );
    }

    #[test]
    fn spans_stay_on_char_boundaries() {
        let samples = ["é'x' «r#\"ü", "\"ß\" 'ä", "/* ü */ ünïcode 'ö' r\"é\"", "$é ${ü} @ü <ä>", "'\u{1F600}' x"];
        for path in ["a.rs", "a.py", "a.sh", "a.html", "a.toml", "a.yml", "a.c", "a.lua", "a.md"] {
            let lang = language(path).unwrap();
            for text in samples {
                for state in [State::Code, State::Comment(1), State::Comment(2), State::Quote(0), State::RawString(1)] {
                    let (spans, _) = line(lang, text, state);
                    for (r, _) in spans {
                        assert!(text.is_char_boundary(r.start) && text.is_char_boundary(r.end), "{path} {text:?} {r:?}");
                        assert!(r.start < r.end && r.end <= text.len());
                    }
                }
            }
        }
    }

    /// `line_states` skips spans and keyword lookups: it must still end each
    /// line in the state `line` does.
    #[test]
    fn line_states_match_line() {
        let extra = ["s = '''a", "b''' + r#\"x", "\"# /* c", "d */ $X <a>", "#!/bin/sh", "[section]", "\"\"\"doc", "end\"\"\""];
        let lines: Vec<&str> = include_str!("highlight.rs").lines().chain(include_str!("../README.md").lines()).chain(extra).collect();
        for path in ["a.rs", "a.py", "a.sh", "a.html", "a.toml", "a.yml", "a.c", "a.lua", "a.md", "a.sql", "a.js", "a.dart", "a.zig", "a.ex", "a.hs"] {
            let lang = language(path).unwrap();
            let mut state = State::Code;
            let expected: Vec<State> = lines
                .iter()
                .map(|text| {
                    let start = state;
                    state = line(lang, text, start).1;
                    start
                })
                .collect();
            assert_eq!(line_states(lang, &lines), expected, "{path}");
        }
    }
}
