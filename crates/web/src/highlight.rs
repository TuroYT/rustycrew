//! Syntax highlighting, shared by code blocks, diffs and files.
//!
//! A small tokenizer written by hand: it knows comments, strings, numbers and words, not
//! grammars. It reads each line once, accepts any text and never drops a character.

/// What a run of code is. The class of each kind is `syntax-` followed by its name in
/// lowercase, defined in `styles/tokens.css`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Token {
    Plain,
    Keyword,
    String,
    Number,
    Comment,
    Function,
    Type,
}

impl Token {
    pub fn class(self) -> &'static str {
        match self {
            Self::Plain => "",
            Self::Keyword => "syntax-keyword",
            Self::String => "syntax-string",
            Self::Number => "syntax-number",
            Self::Comment => "syntax-comment",
            Self::Function => "syntax-function",
            Self::Type => "syntax-type",
        }
    }
}

/// Lines longer than this many bytes are minified code or data: colours would only slow
/// the page down.
const LONGEST: usize = 8_000;

/// Splits one line into runs. `language` is a file extension or the name after a code
/// fence; unknown ones give one plain run.
///
/// For several lines of the same text use a [`Highlighter`], which remembers that a
/// comment or a string is still open.
pub fn line(language: &str, text: &str) -> Vec<(Token, String)> {
    Highlighter::new(language).line(text)
}

/// Highlights the lines of a text in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Highlighter {
    grammar: Option<Grammar>,
    state: State,
}

impl Highlighter {
    pub fn new(language: &str) -> Self {
        Self {
            grammar: grammar(language),
            state: State::Code,
        }
    }

    /// The runs of the next line, given without its line break. They add up to it.
    pub fn line(&mut self, text: &str) -> Vec<(Token, String)> {
        let mut out = Runs::default();
        match self.grammar {
            Some(grammar) if text.len() <= LONGEST => {
                let mut cursor = Cursor { text, at: 0 };
                self.state = grammar.line(&mut cursor, self.state, &mut out);
                // Whatever a grammar left aside is still text.
                out.push(Token::Plain, cursor.rest());
            }
            _ => out.push(Token::Plain, text),
        }
        out.0
    }
}

/// What a line leaves open for the next one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum State {
    Code,
    /// In a block comment, this many levels deep.
    Comment(u32),
    Quoted(&'static Quote),
    /// In a Rust raw string closed by a quote and this many `#`.
    Raw(usize),
    /// Between `<` and `>`.
    Tag,
    TagQuoted(char),
    /// In a Markdown code fence made of this character.
    Fence(char),
    /// This many braces deep in a stylesheet.
    Braces(u32),
    /// In a stylesheet comment, this many braces deep.
    BracesComment(u32),
}

#[derive(Default)]
struct Runs(Vec<(Token, String)>);

impl Runs {
    fn push(&mut self, token: Token, text: &str) {
        if text.is_empty() {
            return;
        }
        match self.0.last_mut() {
            Some((last, run)) if *last == token => run.push_str(text),
            _ => self.0.push((token, text.to_owned())),
        }
    }
}

struct Cursor<'a> {
    text: &'a str,
    /// Always on a character boundary.
    at: usize,
}

impl<'a> Cursor<'a> {
    fn rest(&self) -> &'a str {
        &self.text[self.at..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn starts_with(&self, text: &str) -> bool {
        self.rest().starts_with(text)
    }

    /// Moves `bytes` forward, which must land on a boundary, and returns what was passed.
    fn take(&mut self, bytes: usize) -> &'a str {
        let taken = &self.text[self.at..self.at + bytes];
        self.at += bytes;
        taken
    }

    fn take_while(&mut self, keep: impl Fn(char) -> bool) -> &'a str {
        let rest = self.rest();
        self.take(rest.find(|c| !keep(c)).unwrap_or(rest.len()))
    }

    fn take_char(&mut self) -> &'a str {
        let len = self.peek().map_or(0, char::len_utf8);
        self.take(len)
    }

    fn take_rest(&mut self) -> &'a str {
        self.take(self.rest().len())
    }

    /// Up to and including `end`, and whether it was found.
    fn take_past(&mut self, end: &str) -> (&'a str, bool) {
        match self.rest().find(end) {
            Some(found) => (self.take(found + end.len()), true),
            None => (self.take_rest(), false),
        }
    }

    /// Up to and including `close`, skipping what a backslash escapes.
    fn take_quoted(&mut self, close: &str, escapes: bool) -> (&'a str, bool) {
        let rest = self.rest();
        let mut escaped = false;
        for (at, c) in rest.char_indices() {
            if escaped {
                escaped = false;
            } else if escapes && c == '\\' {
                escaped = true;
            } else if rest[at..].starts_with(close) {
                return (self.take(at + close.len()), true);
            }
        }
        (self.take_rest(), false)
    }

    /// The first character after the blanks that follow.
    fn next_visible(&self) -> Option<char> {
        self.rest().trim_start().chars().next()
    }

    fn before(&self) -> Option<char> {
        self.text[..self.at].chars().next_back()
    }
}

fn is_word_start(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

#[derive(Debug, PartialEq, Eq, Hash)]
struct Quote {
    open: &'static str,
    close: &'static str,
    escapes: bool,
    multiline: bool,
}

const fn quote(mark: &'static str, escapes: bool, multiline: bool) -> Quote {
    Quote {
        open: mark,
        close: mark,
        escapes,
        multiline,
    }
}

const DOUBLE: Quote = quote("\"", true, false);
const SINGLE: Quote = quote("'", true, false);

/// A language made of words, strings and comments.
#[derive(Debug, PartialEq, Eq, Hash)]
struct Words {
    line_comments: &'static [&'static str],
    block_comment: Option<(&'static str, &'static str)>,
    nested_comments: bool,
    /// Longest opening mark first.
    quotes: &'static [Quote],
    /// Words that belong to the string right after them, such as Python's `f"…"`.
    string_prefixes: &'static [&'static str],
    keywords: &'static [&'static str],
    types: &'static [&'static str],
    /// `true`, `None` and the like.
    constants: &'static [&'static str],
    ignore_case: bool,
    /// Words that start with a capital are types.
    capital_types: bool,
    flavour: Flavour,
}

/// What a family of languages does its own way.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Flavour {
    Common,
    /// Lifetimes, raw strings and macros.
    Rust,
    /// `/regular expressions/`, `$` in names and `@decorators`.
    Script,
    /// `@decorators`.
    Python,
    /// `#include`, and `@annotations`.
    C,
}

const C_COMMENT: Option<(&str, &str)> = Some(("/*", "*/"));

static RUST: Words = Words {
    line_comments: &["//"],
    block_comment: C_COMMENT,
    nested_comments: true,
    quotes: &[quote("\"", true, true)],
    string_prefixes: &["b", "c"],
    keywords: &[
        "as",
        "async",
        "await",
        "break",
        "const",
        "continue",
        "crate",
        "dyn",
        "else",
        "enum",
        "extern",
        "fn",
        "for",
        "if",
        "impl",
        "in",
        "let",
        "loop",
        "macro_rules",
        "match",
        "mod",
        "move",
        "mut",
        "pub",
        "ref",
        "return",
        "self",
        "Self",
        "static",
        "struct",
        "super",
        "trait",
        "type",
        "union",
        "unsafe",
        "use",
        "where",
        "while",
        "yield",
    ],
    types: &[
        "bool", "char", "f32", "f64", "i8", "i16", "i32", "i64", "i128", "isize", "str", "u8",
        "u16", "u32", "u64", "u128", "usize",
    ],
    constants: &["true", "false"],
    ignore_case: false,
    capital_types: true,
    flavour: Flavour::Rust,
};

static SCRIPT: Words = Words {
    line_comments: &["//"],
    block_comment: C_COMMENT,
    nested_comments: false,
    quotes: &[DOUBLE, SINGLE, quote("`", true, true)],
    string_prefixes: &[],
    keywords: &[
        "abstract",
        "as",
        "async",
        "await",
        "break",
        "case",
        "catch",
        "class",
        "const",
        "continue",
        "debugger",
        "declare",
        "default",
        "delete",
        "do",
        "else",
        "enum",
        "export",
        "extends",
        "finally",
        "for",
        "from",
        "function",
        "get",
        "if",
        "implements",
        "import",
        "in",
        "instanceof",
        "interface",
        "keyof",
        "let",
        "namespace",
        "new",
        "of",
        "private",
        "protected",
        "public",
        "readonly",
        "return",
        "satisfies",
        "set",
        "static",
        "super",
        "switch",
        "this",
        "throw",
        "try",
        "type",
        "typeof",
        "var",
        "void",
        "while",
        "with",
        "yield",
    ],
    types: &[
        "any", "bigint", "boolean", "never", "number", "object", "string", "symbol", "unknown",
    ],
    constants: &["true", "false", "null", "undefined", "NaN", "Infinity"],
    ignore_case: false,
    capital_types: true,
    flavour: Flavour::Script,
};

static PYTHON: Words = Words {
    line_comments: &["#"],
    block_comment: None,
    nested_comments: false,
    quotes: &[
        quote("\"\"\"", true, true),
        quote("'''", true, true),
        DOUBLE,
        SINGLE,
    ],
    string_prefixes: &[
        "r", "b", "f", "u", "t", "rb", "br", "fr", "rf", "R", "B", "F", "U",
    ],
    keywords: &[
        "and", "as", "assert", "async", "await", "break", "case", "class", "continue", "def",
        "del", "elif", "else", "except", "finally", "for", "from", "global", "if", "import", "in",
        "is", "lambda", "match", "nonlocal", "not", "or", "pass", "raise", "return", "self", "try",
        "type", "while", "with", "yield",
    ],
    types: &[
        "bool", "bytes", "dict", "float", "int", "list", "object", "set", "str", "tuple",
    ],
    constants: &["True", "False", "None"],
    ignore_case: false,
    capital_types: true,
    flavour: Flavour::Python,
};

static GO: Words = Words {
    line_comments: &["//"],
    block_comment: C_COMMENT,
    nested_comments: false,
    quotes: &[DOUBLE, SINGLE, quote("`", false, true)],
    string_prefixes: &[],
    keywords: &[
        "break",
        "case",
        "chan",
        "const",
        "continue",
        "default",
        "defer",
        "else",
        "fallthrough",
        "for",
        "func",
        "go",
        "goto",
        "if",
        "import",
        "interface",
        "map",
        "package",
        "range",
        "return",
        "select",
        "struct",
        "switch",
        "type",
        "var",
    ],
    types: &[
        "any",
        "bool",
        "byte",
        "complex64",
        "complex128",
        "error",
        "float32",
        "float64",
        "int",
        "int8",
        "int16",
        "int32",
        "int64",
        "rune",
        "string",
        "uint",
        "uint8",
        "uint16",
        "uint32",
        "uint64",
        "uintptr",
    ],
    constants: &["true", "false", "nil", "iota"],
    ignore_case: false,
    capital_types: false,
    flavour: Flavour::Common,
};

/// C, C++, Java, C#, Kotlin, Swift, Dart, PHP, Scala: near enough to share their words.
static C_LIKE: Words = Words {
    line_comments: &["//"],
    block_comment: C_COMMENT,
    nested_comments: false,
    quotes: &[quote("\"\"\"", true, true), DOUBLE, SINGLE],
    string_prefixes: &["L", "u8", "u", "U"],
    keywords: &[
        "abstract",
        "alignas",
        "as",
        "async",
        "await",
        "break",
        "case",
        "catch",
        "class",
        "concept",
        "const",
        "constexpr",
        "continue",
        "data",
        "default",
        "defer",
        "delete",
        "do",
        "echo",
        "else",
        "enum",
        "explicit",
        "export",
        "extends",
        "extension",
        "extern",
        "final",
        "finally",
        "for",
        "foreach",
        "friend",
        "fun",
        "func",
        "function",
        "goto",
        "guard",
        "if",
        "implements",
        "import",
        "in",
        "inline",
        "instanceof",
        "interface",
        "internal",
        "is",
        "let",
        "mutable",
        "namespace",
        "new",
        "noexcept",
        "object",
        "operator",
        "out",
        "override",
        "package",
        "private",
        "protected",
        "protocol",
        "public",
        "readonly",
        "ref",
        "return",
        "sealed",
        "sizeof",
        "static",
        "struct",
        "super",
        "switch",
        "synchronized",
        "template",
        "this",
        "throw",
        "throws",
        "trait",
        "try",
        "typedef",
        "typename",
        "union",
        "using",
        "val",
        "var",
        "virtual",
        "volatile",
        "when",
        "where",
        "while",
        "with",
        "yield",
    ],
    types: &[
        "auto", "bool", "boolean", "byte", "char", "decimal", "double", "float", "int", "int8_t",
        "int16_t", "int32_t", "int64_t", "long", "short", "signed", "size_t", "string", "uint",
        "uint8_t", "uint16_t", "uint32_t", "uint64_t", "unsigned", "void", "wchar_t",
    ],
    constants: &["true", "false", "null", "nullptr", "nil", "NULL"],
    ignore_case: false,
    capital_types: true,
    flavour: Flavour::C,
};

static SQL: Words = Words {
    line_comments: &["--"],
    block_comment: C_COMMENT,
    nested_comments: false,
    quotes: &[quote("'", false, true), quote("\"", false, false)],
    string_prefixes: &[],
    keywords: &[
        "add",
        "all",
        "alter",
        "analyze",
        "and",
        "as",
        "asc",
        "begin",
        "between",
        "by",
        "cascade",
        "case",
        "check",
        "column",
        "commit",
        "conflict",
        "constraint",
        "create",
        "cross",
        "database",
        "default",
        "delete",
        "desc",
        "distinct",
        "do",
        "drop",
        "else",
        "end",
        "except",
        "exists",
        "explain",
        "foreign",
        "from",
        "full",
        "group",
        "having",
        "if",
        "in",
        "index",
        "inner",
        "insert",
        "intersect",
        "into",
        "is",
        "join",
        "key",
        "left",
        "like",
        "limit",
        "natural",
        "not",
        "nothing",
        "offset",
        "on",
        "or",
        "order",
        "outer",
        "over",
        "partition",
        "pragma",
        "primary",
        "recursive",
        "references",
        "returning",
        "right",
        "rollback",
        "select",
        "set",
        "table",
        "temporary",
        "then",
        "transaction",
        "trigger",
        "truncate",
        "union",
        "unique",
        "update",
        "using",
        "values",
        "view",
        "when",
        "where",
        "window",
        "with",
    ],
    types: &[
        "bigint",
        "blob",
        "boolean",
        "char",
        "date",
        "decimal",
        "double",
        "float",
        "int",
        "integer",
        "json",
        "jsonb",
        "numeric",
        "real",
        "serial",
        "smallint",
        "text",
        "time",
        "timestamp",
        "timestamptz",
        "uuid",
        "varchar",
    ],
    constants: &["true", "false", "null"],
    ignore_case: true,
    capital_types: false,
    flavour: Flavour::Common,
};

static JSON: Words = Words {
    line_comments: &["//"],
    block_comment: C_COMMENT,
    nested_comments: false,
    quotes: &[DOUBLE, SINGLE],
    string_prefixes: &[],
    keywords: &[],
    types: &[],
    constants: &["true", "false", "null"],
    ignore_case: false,
    capital_types: false,
    flavour: Flavour::Common,
};

const SHELL_KEYWORDS: &[&str] = &[
    "alias", "case", "do", "done", "elif", "else", "esac", "eval", "exec", "exit", "export", "fi",
    "for", "function", "if", "in", "local", "readonly", "return", "select", "set", "shift",
    "source", "then", "time", "trap", "unset", "until", "while",
];

static SHELL_QUOTES: [Quote; 2] = [quote("\"", true, true), quote("'", false, true)];
static TOML_QUOTES: [Quote; 4] = [
    quote("\"\"\"", true, true),
    quote("'''", false, true),
    DOUBLE,
    quote("'", false, false),
];
static YAML_QUOTES: [Quote; 2] = [DOUBLE, quote("'", false, false)];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Grammar {
    Words(&'static Words),
    /// A string before a colon is a key.
    Json,
    Shell,
    Yaml,
    Toml,
    Markup,
    Css,
    Markdown,
    Diff,
}

/// Finds a grammar by extension, file name or fence, such as `rs`, `main.rs`, `rust,ignore`.
fn grammar(language: &str) -> Option<Grammar> {
    let name = language.trim().trim_start_matches(['{', '.']);
    let name = name
        .split(|c: char| !(c.is_alphanumeric() || "+#-_./\\".contains(c)))
        .next()?;
    let name = name.rsplit(['.', '/', '\\']).next()?.to_lowercase();
    Some(match name.as_str() {
        "rs" | "rust" | "ron" => Grammar::Words(&RUST),
        "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts" | "javascript"
        | "typescript" => Grammar::Words(&SCRIPT),
        "py" | "pyi" | "python" | "python3" => Grammar::Words(&PYTHON),
        "go" | "golang" => Grammar::Words(&GO),
        "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh" | "c++" | "m" | "mm" | "cs" | "c#"
        | "csharp" | "java" | "kt" | "kts" | "kotlin" | "swift" | "dart" | "php" | "scala"
        | "groovy" | "gradle" | "zig" | "proto" | "wgsl" | "glsl" | "hlsl" => {
            Grammar::Words(&C_LIKE)
        }
        "sql" | "sqlite" | "postgres" | "postgresql" | "mysql" => Grammar::Words(&SQL),
        "json" | "jsonc" | "json5" | "jsonl" | "ndjson" | "webmanifest" => Grammar::Json,
        "sh" | "bash" | "zsh" | "fish" | "shell" | "console" | "shellsession" | "dockerfile"
        | "makefile" | "just" | "justfile" => Grammar::Shell,
        "yaml" | "yml" => Grammar::Yaml,
        "toml" | "ini" | "cfg" | "conf" | "env" | "properties" | "service" | "desktop" | "lock"
        | "editorconfig" | "gitconfig" => Grammar::Toml,
        "html" | "htm" | "xhtml" | "xml" | "svg" | "vue" | "svelte" | "astro" | "plist" => {
            Grammar::Markup
        }
        "css" | "scss" | "less" | "sass" => Grammar::Css,
        "md" | "mdx" | "markdown" => Grammar::Markdown,
        "diff" | "patch" => Grammar::Diff,
        _ => return None,
    })
}

impl Grammar {
    fn line(self, cursor: &mut Cursor, state: State, out: &mut Runs) -> State {
        match self {
            Self::Words(words) => words_line(words, false, cursor, state, out),
            Self::Json => words_line(&JSON, true, cursor, state, out),
            Self::Shell => shell_line(cursor, state, out),
            Self::Yaml => yaml_line(cursor, out),
            Self::Toml => toml_line(cursor, state, out),
            Self::Markup => markup_line(cursor, state, out),
            Self::Css => css_line(cursor, state, out),
            Self::Markdown => markdown_line(cursor, state, out),
            Self::Diff => diff_line(cursor, out),
        }
    }
}

/// Ends a string that a previous line left open.
fn resume_quote(quote: &'static Quote, cursor: &mut Cursor, out: &mut Runs) -> State {
    let (text, closed) = cursor.take_quoted(quote.close, quote.escapes);
    out.push(Token::String, text);
    if closed {
        State::Code
    } else {
        State::Quoted(quote)
    }
}

/// Reads a string whose opening mark is next, if there is one.
fn open_quote(quotes: &'static [Quote], cursor: &mut Cursor, out: &mut Runs) -> Option<State> {
    let quote = quotes.iter().find(|quote| cursor.starts_with(quote.open))?;
    out.push(Token::String, cursor.take(quote.open.len()));
    let state = resume_quote(quote, cursor, out);
    // An apostrophe in a comment-like place must not swallow the rest of the file.
    Some(if quote.multiline { state } else { State::Code })
}

fn block_comment(words: &Words, mut depth: u32, cursor: &mut Cursor, out: &mut Runs) -> State {
    let Some((open, close)) = words.block_comment else {
        return State::Code;
    };
    let start = cursor.at;
    while depth > 0 && !cursor.rest().is_empty() {
        if cursor.starts_with(close) {
            cursor.take(close.len());
            depth -= 1;
        } else if words.nested_comments && cursor.starts_with(open) {
            cursor.take(open.len());
            depth += 1;
        } else {
            cursor.take_char();
        }
    }
    out.push(Token::Comment, &cursor.text[start..cursor.at]);
    if depth > 0 {
        State::Comment(depth)
    } else {
        State::Code
    }
}

fn raw_string(hashes: usize, cursor: &mut Cursor, out: &mut Runs) -> State {
    let close = format!("\"{}", "#".repeat(hashes));
    let (text, closed) = cursor.take_past(&close);
    out.push(Token::String, text);
    if closed {
        State::Code
    } else {
        State::Raw(hashes)
    }
}

/// Digits with their separators, base and suffix: `0xff_u8`, `1_000`, `1.5e-3`. Stops at
/// the dots of `0..10`.
fn number<'a>(cursor: &mut Cursor<'a>) -> &'a str {
    let rest = cursor.rest();
    let hex = rest.starts_with("0x") || rest.starts_with("0X");
    let mut chars = rest.char_indices().peekable();
    let mut before = ' ';
    let mut end = rest.len();
    while let Some((at, c)) = chars.next() {
        let next_is_digit = chars.peek().is_some_and(|(_, next)| next.is_ascii_digit());
        let part = is_word(c)
            || (c == '.' && next_is_digit)
            || (!hex && matches!(c, '+' | '-') && matches!(before, 'e' | 'E') && next_is_digit);
        if !part {
            end = at;
            break;
        }
        before = c;
    }
    cursor.take(end)
}

fn words_line(
    words: &'static Words,
    keys: bool,
    cursor: &mut Cursor,
    state: State,
    out: &mut Runs,
) -> State {
    let mut state = match state {
        State::Comment(depth) => block_comment(words, depth, cursor, out),
        State::Quoted(quote) => resume_quote(quote, cursor, out),
        State::Raw(hashes) => raw_string(hashes, cursor, out),
        _ => State::Code,
    };
    // Where a regular expression may start, and whether one can still end on this line.
    let mut operand = true;
    let mut regex = words.flavour == Flavour::Script;
    while state == State::Code {
        let Some(c) = cursor.peek() else { break };
        if c.is_whitespace() {
            out.push(Token::Plain, cursor.take_while(char::is_whitespace));
            continue;
        }
        if words
            .line_comments
            .iter()
            .any(|mark| cursor.starts_with(mark))
        {
            out.push(Token::Comment, cursor.take_rest());
            break;
        }
        if words
            .block_comment
            .is_some_and(|(open, _)| cursor.starts_with(open))
        {
            let open = words.block_comment.map_or(0, |(open, _)| open.len());
            out.push(Token::Comment, cursor.take(open));
            state = block_comment(words, 1, cursor, out);
            continue;
        }
        if keys && matches!(c, '"' | '\'') {
            json_string(c, cursor, out);
            continue;
        }
        if let Some(after) = open_quote(words.quotes, cursor, out) {
            state = after;
            operand = false;
            continue;
        }
        if c.is_ascii_digit() {
            out.push(Token::Number, number(cursor));
            operand = false;
            continue;
        }
        let dollar = words.flavour == Flavour::Script && c == '$';
        if is_word_start(c) || dollar {
            let word = cursor.take_while(|c| is_word(c) || (dollar && c == '$'));
            if let Some(after) = string_after_prefix(words, word, cursor, out) {
                state = after;
                operand = false;
                continue;
            }
            let token = word_token(words, word, cursor);
            out.push(token, word);
            operand = token == Token::Keyword;
            continue;
        }
        if regex && c == '/' && operand {
            match take_regex(cursor) {
                Some(text) => out.push(Token::String, text),
                None => regex = false,
            }
            operand = false;
            if regex {
                continue;
            }
        }
        symbol(words.flavour, c, cursor, out);
        operand = !matches!(c, ')' | ']' | '}');
    }
    state
}

/// A quoted JSON text: a key when a colon follows.
fn json_string(mark: char, cursor: &mut Cursor, out: &mut Runs) {
    let start = cursor.at;
    cursor.take_char();
    cursor.take_quoted(if mark == '"' { "\"" } else { "'" }, true);
    let token = if cursor.next_visible() == Some(':') {
        Token::Function
    } else {
        Token::String
    };
    out.push(token, &cursor.text[start..cursor.at]);
}

/// The string that starts right after a word such as `r` or `f`, word included.
fn string_after_prefix(
    words: &'static Words,
    word: &str,
    cursor: &mut Cursor,
    out: &mut Runs,
) -> Option<State> {
    if words.flavour == Flavour::Rust && matches!(word, "r" | "br" | "cr") {
        let hashes = cursor.rest().bytes().take_while(|b| *b == b'#').count();
        if cursor.rest()[hashes..].starts_with('"') {
            out.push(Token::String, word);
            out.push(Token::String, cursor.take(hashes + 1));
            return Some(raw_string(hashes, cursor, out));
        }
    }
    let quoted = words
        .quotes
        .iter()
        .any(|quote| cursor.starts_with(quote.open));
    if quoted && words.string_prefixes.contains(&word) {
        out.push(Token::String, word);
        return open_quote(words.quotes, cursor, out);
    }
    None
}

fn word_token(words: &Words, word: &str, after: &Cursor) -> Token {
    let lower;
    let known = if words.ignore_case {
        lower = word.to_lowercase();
        lower.as_str()
    } else {
        word
    };
    if words.keywords.contains(&known) {
        return Token::Keyword;
    }
    if words.constants.contains(&known) {
        return Token::Number;
    }
    if words.types.contains(&known) {
        return Token::Type;
    }
    let rest = after.rest();
    let is_macro =
        words.flavour == Flavour::Rust && rest.starts_with('!') && !rest.starts_with("!=");
    let capital = words.capital_types && word.starts_with(char::is_uppercase);
    if is_macro || (rest.starts_with('(') && !capital) {
        Token::Function
    } else if capital {
        Token::Type
    } else {
        Token::Plain
    }
}

/// `/…/flags`, when it closes before the end of the line.
fn take_regex<'a>(cursor: &mut Cursor<'a>) -> Option<&'a str> {
    let rest = cursor.rest();
    let mut escaped = false;
    let mut in_class = false;
    for (at, c) in rest.char_indices().skip(1) {
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            '\\' => escaped = true,
            '[' => in_class = true,
            ']' => in_class = false,
            '/' if !in_class => {
                let flags = &rest[at + 1..];
                let flags = flags.len()
                    - flags
                        .trim_start_matches(|c: char| c.is_ascii_lowercase())
                        .len();
                return Some(cursor.take(at + 1 + flags));
            }
            _ => {}
        }
    }
    None
}

/// Anything that is neither a word, a number nor a string.
fn symbol(flavour: Flavour, c: char, cursor: &mut Cursor, out: &mut Runs) {
    let word_follows = cursor.rest()[c.len_utf8()..].starts_with(is_word_start);
    match (flavour, c) {
        (Flavour::Rust, '\'') => {
            let mut after = cursor.rest().chars().skip(1);
            let (first, second) = (after.next(), after.next());
            if first == Some('\\') || (first.is_some() && second == Some('\'')) {
                let start = cursor.at;
                cursor.take_char();
                cursor.take_quoted("'", true);
                out.push(Token::String, &cursor.text[start..cursor.at]);
            } else {
                // A lifetime.
                let start = cursor.at;
                cursor.take_char();
                cursor.take_while(is_word);
                out.push(Token::Type, &cursor.text[start..cursor.at]);
            }
        }
        (Flavour::Script | Flavour::Python | Flavour::C, '@') if word_follows => {
            let start = cursor.at;
            cursor.take_char();
            cursor.take_while(|c| is_word(c) || c == '.');
            out.push(Token::Function, &cursor.text[start..cursor.at]);
        }
        (Flavour::C, '#') if word_follows => {
            let start = cursor.at;
            cursor.take_char();
            cursor.take_while(is_word);
            out.push(Token::Keyword, &cursor.text[start..cursor.at]);
        }
        _ => out.push(Token::Plain, cursor.take_char()),
    }
}

fn shell_line(cursor: &mut Cursor, state: State, out: &mut Runs) -> State {
    let mut state = match state {
        State::Quoted(quote) => resume_quote(quote, cursor, out),
        _ => State::Code,
    };
    // The next word is a command, not an argument.
    let mut command = cursor.at == 0;
    while state == State::Code {
        let Some(c) = cursor.peek() else { break };
        let starts_word = cursor
            .before()
            .is_none_or(|b| b.is_whitespace() || "();&|".contains(b));
        if c.is_whitespace() {
            out.push(Token::Plain, cursor.take_while(char::is_whitespace));
        } else if c == '#' && starts_word {
            out.push(Token::Comment, cursor.take_rest());
        } else if let Some(after) = open_quote(&SHELL_QUOTES, cursor, out) {
            state = after;
            command = false;
        } else if c == '\\' {
            out.push(Token::Plain, cursor.take_char());
            out.push(Token::Plain, cursor.take_char());
        } else if c == '$' {
            let start = cursor.at;
            cursor.take_char();
            if cursor.peek() == Some('{') {
                cursor.take_past("}");
            } else if cursor.peek().is_some_and(is_word_start) {
                cursor.take_while(is_word);
            } else if cursor
                .peek()
                .is_some_and(|c| "0123456789?!#@*$-".contains(c))
            {
                cursor.take_char();
            }
            let token = if cursor.at - start > 1 {
                Token::Type
            } else {
                Token::Plain
            };
            // A prompt, as in `$ cargo test`.
            command = start == 0 && token == Token::Plain;
            out.push(token, &cursor.text[start..cursor.at]);
        } else if "|&;()`{".contains(c) {
            out.push(Token::Plain, cursor.take_char());
            command = true;
        } else {
            let word =
                cursor.take_while(|c| !c.is_whitespace() && !"|&;()`{}$\"'\\=<>".contains(c));
            if word.is_empty() {
                out.push(Token::Plain, cursor.take_char());
                continue;
            }
            let assigned = cursor.starts_with("=") && !word.starts_with('-');
            let token = if starts_word && SHELL_KEYWORDS.contains(&word) {
                Token::Keyword
            } else if assigned && starts_word {
                Token::Type
            } else if command {
                Token::Function
            } else if word.bytes().all(|b| b.is_ascii_digit()) {
                Token::Number
            } else {
                Token::Plain
            };
            out.push(token, word);
            command = match token {
                Token::Keyword => !matches!(word, "export" | "local" | "for" | "in" | "case"),
                Token::Type => true,
                _ => false,
            };
            if assigned {
                out.push(Token::Plain, cursor.take_char());
                // What is assigned is not a command.
                let value = cursor.take_while(|c| !c.is_whitespace() && !"|&;()`$\"'".contains(c));
                out.push(Token::Plain, value);
            }
        }
    }
    state
}

/// A bare value of a configuration file.
fn scalar(text: &str) -> Token {
    let text = text.trim();
    let words = [
        "true", "false", "null", "yes", "no", "on", "off", "~", "inf", "nan",
    ];
    let digits = text.trim_start_matches(['-', '+']);
    if words.contains(&text.to_lowercase().as_str()) {
        Token::Keyword
    } else if digits.starts_with(|c: char| c.is_ascii_digit())
        && digits
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._:+-".contains(c))
    {
        Token::Number
    } else {
        Token::Plain
    }
}

/// Where a comment starts: a `#` at the beginning or after a blank.
fn comment_start(text: &str) -> usize {
    let mut blank = true;
    for (at, c) in text.char_indices() {
        if c == '#' && blank {
            return at;
        }
        blank = c.is_whitespace();
    }
    text.len()
}

fn yaml_line(cursor: &mut Cursor, out: &mut Runs) -> State {
    out.push(Token::Plain, cursor.take_while(char::is_whitespace));
    if cursor.starts_with("---") || cursor.starts_with("...") {
        out.push(Token::Comment, cursor.take_rest());
        return State::Code;
    }
    while cursor.starts_with("- ") {
        out.push(Token::Keyword, cursor.take(1));
        out.push(Token::Plain, cursor.take_while(char::is_whitespace));
    }
    if !cursor.starts_with("#") {
        let key = yaml_key(cursor.rest());
        out.push(Token::Function, cursor.take(key));
        if key > 0 {
            out.push(Token::Plain, cursor.take(1));
        }
    }
    while let Some(c) = cursor.peek() {
        let after_blank = cursor
            .before()
            .is_none_or(|b| b.is_whitespace() || "[{,".contains(b));
        if c.is_whitespace() || "[]{},".contains(c) {
            out.push(Token::Plain, cursor.take_char());
        } else if c == '#' && after_blank {
            out.push(Token::Comment, cursor.take_rest());
        } else if after_blank && open_quote(&YAML_QUOTES, cursor, out).is_some() {
            // Read in the condition.
        } else if after_blank && matches!(c, '&' | '*' | '!') {
            out.push(Token::Type, cursor.take_while(|c| !c.is_whitespace()));
        } else {
            let rest = cursor.rest();
            let value = &rest[..rest.find([',', ']', '}']).unwrap_or(rest.len())];
            let end = comment_start(value);
            let text = cursor.take(end.max(c.len_utf8()));
            out.push(scalar(text), text);
        }
    }
    State::Code
}

/// The length of the key at the start, or 0. A colon ends a key before a blank only.
fn yaml_key(text: &str) -> usize {
    let start = match text.chars().next() {
        Some(mark @ ('"' | '\'')) => match text[1..].find(mark) {
            Some(end) => end + 2,
            None => return 0,
        },
        _ => 0,
    };
    let mut colons = text[start..].match_indices(':').map(|(at, _)| start + at);
    let end = colons.find(|at| {
        text[at + 1..]
            .chars()
            .next()
            .is_none_or(char::is_whitespace)
    });
    end.filter(|end| comment_start(&text[..*end]) == *end)
        .unwrap_or(0)
}

fn toml_line(cursor: &mut Cursor, state: State, out: &mut Runs) -> State {
    let mut state = match state {
        State::Quoted(quote) => resume_quote(quote, cursor, out),
        _ => State::Code,
    };
    if cursor.at == 0 {
        out.push(Token::Plain, cursor.take_while(char::is_whitespace));
        let rest = cursor.rest();
        if rest.starts_with('[') && !rest.contains('=') && !rest.trim_end().ends_with(',') {
            let end = rest.rfind(']').map_or(rest.len(), |at| at + 1);
            out.push(Token::Type, cursor.take(end));
        } else if !rest.starts_with(['#', ';', '"']) {
            let key = rest.find('=').unwrap_or(0);
            out.push(Token::Function, cursor.take(key));
        }
    }
    while state == State::Code {
        let Some(c) = cursor.peek() else { break };
        if matches!(c, '#' | ';') && cursor.before().is_none_or(char::is_whitespace) {
            out.push(Token::Comment, cursor.take_rest());
        } else if let Some(after) = open_quote(&TOML_QUOTES, cursor, out) {
            state = after;
        } else if is_word(c) || matches!(c, '-' | '+') {
            let text = cursor.take_while(|c| is_word(c) || "-+.:".contains(c));
            let is_key = cursor.next_visible() == Some('=');
            out.push(
                if is_key {
                    Token::Function
                } else {
                    scalar(text)
                },
                text,
            );
        } else {
            out.push(Token::Plain, cursor.take_char());
        }
    }
    state
}

fn markup_line(cursor: &mut Cursor, state: State, out: &mut Runs) -> State {
    let mut state = state;
    while let Some(c) = cursor.peek() {
        match state {
            State::Comment(_) => {
                let (text, closed) = cursor.take_past("-->");
                out.push(Token::Comment, text);
                if closed {
                    state = State::Code;
                }
            }
            State::TagQuoted(mark) => {
                let (text, closed) = cursor.take_past(if mark == '"' { "\"" } else { "'" });
                out.push(Token::String, text);
                if closed {
                    state = State::Tag;
                }
            }
            State::Tag => match c {
                '>' => {
                    out.push(Token::Plain, cursor.take_char());
                    state = State::Code;
                }
                '"' | '\'' => {
                    out.push(Token::String, cursor.take_char());
                    state = State::TagQuoted(c);
                }
                c if is_word_start(c) || matches!(c, ':' | '@') => {
                    let name = cursor.take_while(|c| is_word(c) || "-:@.".contains(c));
                    out.push(Token::Function, name);
                }
                _ => out.push(Token::Plain, cursor.take_char()),
            },
            _ if cursor.starts_with("<!--") => {
                out.push(Token::Comment, cursor.take(4));
                state = State::Comment(1);
            }
            _ if c == '<' => {
                let rest = &cursor.rest()[1..];
                let marks = rest.len() - rest.trim_start_matches(['/', '!', '?']).len();
                if rest[marks..].starts_with(is_word_start) {
                    out.push(Token::Plain, cursor.take(1 + marks));
                    let name = cursor.take_while(|c| is_word(c) || "-:.".contains(c));
                    out.push(Token::Keyword, name);
                    state = State::Tag;
                } else {
                    out.push(Token::Plain, cursor.take_char());
                }
            }
            _ if c == '&' => {
                let start = cursor.at;
                cursor.take_char();
                cursor.take_while(|c| c.is_ascii_alphanumeric() || c == '#');
                let entity = cursor.starts_with(";") && cursor.at - start > 1;
                if entity {
                    cursor.take_char();
                }
                let token = if entity { Token::Number } else { Token::Plain };
                out.push(token, &cursor.text[start..cursor.at]);
            }
            _ => out.push(Token::Plain, cursor.take_while(|c| !matches!(c, '<' | '&'))),
        }
    }
    state
}

fn css_line(cursor: &mut Cursor, state: State, out: &mut Runs) -> State {
    static QUOTES: [Quote; 2] = [DOUBLE, SINGLE];
    let (mut depth, mut comment) = match state {
        State::Braces(depth) => (depth, false),
        State::BracesComment(depth) => (depth, true),
        _ => (0, false),
    };
    // A colon before the last opening brace belongs to a selector: `a:hover {`.
    let selector_end = cursor.text.rfind('{').unwrap_or(0);
    let mut value = false;
    while let Some(c) = cursor.peek() {
        if comment || cursor.starts_with("/*") {
            let start = cursor.at;
            if !comment {
                cursor.take(2);
            }
            comment = !cursor.take_past("*/").1;
            out.push(Token::Comment, &cursor.text[start..cursor.at]);
        } else if cursor.starts_with("//") && cursor.before() != Some(':') {
            out.push(Token::Comment, cursor.take_rest());
        } else if open_quote(&QUOTES, cursor, out).is_some() {
            // Read in the condition.
        } else if c.is_ascii_digit() {
            let start = cursor.at;
            cursor.take_while(|c| c.is_ascii_alphanumeric() || c == '.');
            if cursor.starts_with("%") {
                cursor.take_char();
            }
            out.push(Token::Number, &cursor.text[start..cursor.at]);
        } else if matches!(c, '.' | '#' | '@' | '$') || is_word_start(c) || c == '-' {
            let start = cursor.at;
            cursor.take_char();
            cursor.take_while(|c| is_word(c) || c == '-');
            let word = &cursor.text[start..cursor.at];
            let property = depth > 0
                && !value
                && cursor.at >= selector_end
                && cursor.next_visible() == Some(':');
            let token = match c {
                '@' => Token::Keyword,
                '#' if value => Token::Number,
                '.' | '#' if word.len() > 1 => Token::Type,
                '.' | '#' => Token::Plain,
                _ if property => Token::Function,
                _ if word.starts_with("--") || c == '$' => Token::Function,
                _ if cursor.starts_with("(") => Token::Function,
                _ if !value && cursor.at < selector_end => Token::Keyword,
                _ => Token::Plain,
            };
            out.push(token, word);
        } else {
            match c {
                '{' => depth += 1,
                '}' => depth = depth.saturating_sub(1),
                _ => {}
            }
            value = match c {
                ':' => depth > 0 && cursor.at >= selector_end,
                ';' | '{' | '}' => false,
                _ => value,
            };
            out.push(Token::Plain, cursor.take_char());
        }
    }
    if comment {
        State::BracesComment(depth)
    } else {
        State::Braces(depth)
    }
}

fn markdown_line(cursor: &mut Cursor, state: State, out: &mut Runs) -> State {
    let trimmed = cursor.rest().trim_start();
    let fence = ['`', '~']
        .into_iter()
        .find(|mark| trimmed.bytes().take_while(|b| *b == *mark as u8).count() >= 3);
    if let State::Fence(open) = state {
        let closes = fence == Some(open) && trimmed.trim_end().chars().all(|c| c == open);
        let token = if closes {
            Token::Comment
        } else {
            Token::String
        };
        out.push(token, cursor.take_rest());
        return if closes { State::Code } else { state };
    }
    if let Some(mark) = fence {
        out.push(Token::Comment, cursor.take_rest());
        return State::Fence(mark);
    }
    let hashes = trimmed.bytes().take_while(|b| *b == b'#').count();
    if (1..=6).contains(&hashes) && trimmed[hashes..].starts_with(' ') {
        out.push(Token::Keyword, cursor.take_rest());
        return State::Code;
    }
    out.push(Token::Plain, cursor.take_while(char::is_whitespace));
    if cursor.starts_with(">") {
        out.push(Token::Comment, cursor.take_rest());
        return State::Code;
    }
    let digits = trimmed.bytes().take_while(u8::is_ascii_digit).count();
    let numbered = digits > 0 && trimmed[digits..].starts_with(". ");
    if ["- ", "* ", "+ "]
        .iter()
        .any(|mark| trimmed.starts_with(mark))
    {
        out.push(Token::Keyword, cursor.take(1));
    } else if numbered {
        out.push(Token::Keyword, cursor.take(digits + 1));
    }
    markdown_inline(cursor, out);
    State::Code
}

fn markdown_inline(cursor: &mut Cursor, out: &mut Runs) {
    while let Some(c) = cursor.peek() {
        match c {
            '`' => {
                let start = cursor.at;
                cursor.take_char();
                let (_, closed) = cursor.take_past("`");
                let token = if closed { Token::String } else { Token::Plain };
                out.push(token, &cursor.text[start..cursor.at]);
            }
            ']' if cursor.starts_with("](") => {
                out.push(Token::Plain, cursor.take(2));
                out.push(Token::Type, cursor.take_while(|c| c != ')'));
            }
            '\\' => {
                out.push(Token::Plain, cursor.take_char());
                out.push(Token::Plain, cursor.take_char());
            }
            _ => {
                let start = cursor.at;
                cursor.take_char();
                cursor.take_while(|c| !matches!(c, '`' | ']' | '\\'));
                out.push(Token::Plain, &cursor.text[start..cursor.at]);
            }
        }
    }
}

fn diff_line(cursor: &mut Cursor, out: &mut Runs) -> State {
    let heading = ["diff ", "index ", "+++ ", "--- ", "\\ "];
    let token = if heading.iter().any(|mark| cursor.starts_with(mark)) {
        Token::Comment
    } else if cursor.starts_with("@@") {
        Token::Function
    } else if cursor.starts_with("+") {
        Token::String
    } else if cursor.starts_with("-") {
        Token::Number
    } else {
        Token::Plain
    };
    out.push(token, cursor.take_rest());
    State::Code
}

#[cfg(test)]
mod tests {
    use super::*;
    use Token::{Comment, Function, Keyword, Number, Plain, String as Str, Type};
    use std::time::{Duration, Instant};

    const LANGUAGES: &[&str] = &[
        "rs", "ts", "py", "go", "c", "sql", "json", "sh", "yaml", "toml", "html", "css", "md",
        "diff", "nope", "",
    ];

    fn runs(language: &str, text: &str) -> Vec<(Token, String)> {
        line(language, text)
    }

    /// The runs that are not plain.
    fn marked(language: &str, text: &str) -> Vec<(Token, String)> {
        let mut runs = runs(language, text);
        runs.retain(|(token, _)| *token != Plain);
        runs
    }

    #[track_caller]
    fn check(language: &str, text: &str, expected: &[(Token, &str)]) {
        let expected: Vec<_> = expected
            .iter()
            .map(|(token, text)| (*token, (*text).to_owned()))
            .collect();
        assert_eq!(marked(language, text), expected, "{language}: {text}");
    }

    /// Text made of the pieces that open and close things, cut anywhere.
    fn samples() -> impl Iterator<Item = String> {
        const PIECES: &[&str] = &[
            "\"", "'", "`", "\"\"\"", "'''", "r#\"", "\"#", "#", "//", "/*", "*/", "/", "\\", "é",
            "🦀", "漢", "\u{301}", "\u{200d}", " ", "\t", "<", ">", "<!--", "-->", "&amp;", "&",
            "{", "}", "(", ")", "[", "]", "$", "${", "@", ":", ";", "=", "-", "--", "- ", "0",
            "1e-", "0x", ".", "..", "fn", "let", "true", "null", "a", "A", "_", "```", "~~~", "+",
            "!", "%", "\r", "\0", "\u{feff}", "](", ",", "|", "#[", "'a", "b'", "r", "br##\"",
            "f\"",
        ];
        // xorshift: the same texts at every run.
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        std::iter::repeat_with(move || {
            let mut next = || {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                seed as usize
            };
            let length = next() % 14;
            (0..length).map(|_| PIECES[next() % PIECES.len()]).collect()
        })
        .take(6_000)
    }

    #[test]
    fn runs_add_up_to_the_line_whatever_came_before() {
        for language in LANGUAGES {
            let mut highlighter = Highlighter::new(language);
            for text in samples() {
                let found = highlighter.line(&text);
                let joined: String = found.iter().map(|(_, run)| run.as_str()).collect();
                assert_eq!(joined, text, "{language}");
                assert!(found.iter().all(|(_, run)| !run.is_empty()));
                assert!(found.windows(2).all(|pair| pair[0].0 != pair[1].0));
            }
        }
    }

    #[test]
    fn time_grows_with_the_length_only() {
        for language in LANGUAGES {
            for piece in [
                "/", "(/[", "'", "\"", "\\", "<", "&", "{", "`", "[", "a:", "- ", "#", "r#", "é",
                "0", "$", "${", "/*", "a ", ".",
            ] {
                let text = piece.repeat(LONGEST / piece.len());
                let start = Instant::now();
                let _ = runs(language, &text);
                let spent = start.elapsed();
                assert!(
                    spent < Duration::from_millis(400),
                    "{language} {piece} {spent:?}"
                );
            }
        }
    }

    #[test]
    fn very_long_lines_stay_plain() {
        let long = "1".repeat(LONGEST + 1);
        assert_eq!(runs("rs", &long), [(Plain, long.clone())]);
        assert_eq!(runs("rs", &long[1..]), [(Number, long[1..].to_owned())]);
        assert_eq!(runs("rs", ""), []);
    }

    #[test]
    fn languages_are_found_by_extension_fence_and_file_name() {
        for name in [
            "rs",
            "Rust",
            "rust,ignore",
            "rust ignore",
            ".rs",
            "src/main.rs",
            "{rust}",
        ] {
            assert_eq!(grammar(name), Some(Grammar::Words(&RUST)), "{name}");
        }
        assert_eq!(grammar("c++"), Some(Grammar::Words(&C_LIKE)));
        for name in ["", " ", "nope", "é", ","] {
            assert_eq!(grammar(name), None, "{name}");
        }
    }

    #[test]
    fn rust() {
        check(
            "rs",
            "pub fn a(x: &'a str) -> Option<u8> { b!(x) } // é",
            &[
                (Keyword, "pub"),
                (Keyword, "fn"),
                (Function, "a"),
                (Type, "'a"),
                (Type, "str"),
                (Type, "Option"),
                (Type, "u8"),
                (Function, "b"),
                (Comment, "// é"),
            ],
        );
        check(
            "rs",
            r##"let c = ['"', '\'', 'é']; r#"a"b"#; b"x\"y" "##,
            &[
                (Keyword, "let"),
                (Str, "'\"'"),
                (Str, "'\\''"),
                (Str, "'é'"),
                (Str, "r#\"a\"b\"#"),
                (Str, "b\"x\\\"y\""),
            ],
        );
        check(
            "rs",
            "0..10 1.5e-3 0xff_u8 x != y",
            &[
                (Number, "0"),
                (Number, "10"),
                (Number, "1.5e-3"),
                (Number, "0xff_u8"),
            ],
        );
    }

    #[test]
    fn comments_and_strings_go_on_over_lines() {
        let mut rust = Highlighter::new("rs");
        assert_eq!(
            rust.line("a /* b /* c */"),
            [(Plain, "a ".into()), (Comment, "/* b /* c */".into())]
        );
        assert_eq!(rust.line("still"), [(Comment, "still".into())]);
        assert_eq!(
            rust.line("*/ 1"),
            [
                (Comment, "*/".into()),
                (Plain, " ".into()),
                (Number, "1".into())
            ]
        );
        assert_eq!(rust.line("r##\"a"), [(Str, "r##\"a".into())]);
        assert_eq!(rust.line("\"# é"), [(Str, "\"# é".into())]);
        assert_eq!(
            rust.line("\"##;"),
            [(Str, "\"##".into()), (Plain, ";".into())]
        );

        let mut python = Highlighter::new("py");
        assert_eq!(
            python.line("x = f\"\"\"a").last(),
            Some(&(Str, "f\"\"\"a".into()))
        );
        assert_eq!(
            python.line("b\"\"\" + 'c").first(),
            Some(&(Str, "b\"\"\"".into()))
        );
        // An unclosed quote ends with its line.
        assert_eq!(python.line("d"), [(Plain, "d".into())]);
    }

    #[test]
    fn scripts_tell_a_division_from_a_regular_expression() {
        check("ts", "a / b / c", &[]);
        check(
            "ts",
            "x = /[/\"]+/gi.test(s)",
            &[(Str, "/[/\"]+/gi"), (Function, "test")],
        );
        check("ts", "return /a/", &[(Keyword, "return"), (Str, "/a/")]);
        check("ts", "(/[(/[", &[]);
        check(
            "tsx",
            "const $a: string = `é${b}`",
            &[(Keyword, "const"), (Type, "string"), (Str, "`é${b}`")],
        );
    }

    #[test]
    fn data_files_mark_their_keys() {
        check(
            "json",
            r#"{"a\"b": [1, "x", null]}"#,
            &[
                (Function, r#""a\"b""#),
                (Number, "1"),
                (Str, "\"x\""),
                (Number, "null"),
            ],
        );
        check(
            "yaml",
            "- name: été # note",
            &[(Keyword, "-"), (Function, "name"), (Comment, "# note")],
        );
        check("yaml", "url: http://a#b", &[(Function, "url")]);
        check(
            "yaml",
            "a: [1, true, 'x']",
            &[
                (Function, "a"),
                (Number, "1"),
                (Keyword, "true"),
                (Str, "'x'"),
            ],
        );
        check("toml", "[[bin]]", &[(Type, "[[bin]]")]);
        check(
            "toml",
            "serde = { version = \"1\", optional = true } # é",
            &[
                (Function, "serde "),
                (Function, "version"),
                (Str, "\"1\""),
                (Function, "optional"),
                (Keyword, "true"),
                (Comment, "# é"),
            ],
        );
    }

    #[test]
    fn shell_commands_and_variables() {
        check(
            "sh",
            "FOO=1 cargo test \"$A\" | grep -c ${B} # é",
            &[
                (Type, "FOO"),
                (Function, "cargo"),
                (Str, "\"$A\""),
                (Function, "grep"),
                (Type, "${B}"),
                (Comment, "# é"),
            ],
        );
        check("console", "$ ls a#b", &[(Function, "ls")]);
        check(
            "sh",
            "if true; then",
            &[(Keyword, "if"), (Function, "true"), (Keyword, "then")],
        );
    }

    #[test]
    fn markup_and_styles() {
        check(
            "html",
            "<a href=\"é\">b &amp; c</a><!-- d -->",
            &[
                (Keyword, "a"),
                (Function, "href"),
                (Str, "\"é\""),
                (Number, "&amp;"),
                (Keyword, "a"),
                (Comment, "<!-- d -->"),
            ],
        );
        check("html", "1 < 2 && 3", &[]);
        let mut css = Highlighter::new("css");
        assert_eq!(css.line("a:hover {")[0], (Keyword, "a".into()));
        assert_eq!(css.line("  color: #fff;")[1], (Function, "color".into()));
        assert_eq!(css.line("  /* é")[1], (Comment, "/* é".into()));
        assert_eq!(css.line("*/ width: 1.5rem")[2], (Function, "width".into()));
        assert_eq!(css.line("}"), [(Plain, "}".into())]);
    }

    #[test]
    fn sql_ignores_case() {
        check(
            "sql",
            "SELECT id FROM t WHERE a = 'it''s' -- é",
            &[
                (Keyword, "SELECT"),
                (Keyword, "FROM"),
                (Keyword, "WHERE"),
                (Str, "'it''s'"),
                (Comment, "-- é"),
            ],
        );
    }

    #[test]
    fn markdown_and_diffs() {
        check("md", "# Été", &[(Keyword, "# Été")]);
        check("md", "#tag", &[]);
        check(
            "md",
            "1. a `b` [c](d)",
            &[(Keyword, "1."), (Str, "`b`"), (Type, "d")],
        );
        let mut markdown = Highlighter::new("md");
        assert_eq!(markdown.line("```rust"), [(Comment, "```rust".into())]);
        assert_eq!(markdown.line("# a"), [(Str, "# a".into())]);
        assert_eq!(markdown.line("```"), [(Comment, "```".into())]);
        assert_eq!(markdown.line("a"), [(Plain, "a".into())]);
        check("diff", "+++ b/a", &[(Comment, "+++ b/a")]);
        check("diff", "+a", &[(Str, "+a")]);
        check("diff", "-é", &[(Number, "-é")]);
        check("diff", "@@ -1 +1 @@", &[(Function, "@@ -1 +1 @@")]);
    }

    #[test]
    fn python_go_and_c() {
        check(
            "py",
            "@app.get('/é')",
            &[(Function, "@app.get"), (Str, "'/é'")],
        );
        check(
            "go",
            "func f() error { return nil }",
            &[
                (Keyword, "func"),
                (Function, "f"),
                (Type, "error"),
                (Keyword, "return"),
                (Number, "nil"),
            ],
        );
        check(
            "cpp",
            "#include <a> int x = 'y';",
            &[(Keyword, "#include"), (Type, "int"), (Str, "'y'")],
        );
    }
}
