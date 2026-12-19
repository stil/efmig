//! Highlights the short C# snippets that configure a DbContext.
//!
//! There is no parsing, so types are recognised by their capital letter.

use super::Token;

const KEYWORDS: &[&str] = &[
    "abstract",
    "as",
    "async",
    "await",
    "base",
    "bool",
    "break",
    "byte",
    "case",
    "catch",
    "char",
    "checked",
    "class",
    "const",
    "continue",
    "decimal",
    "default",
    "delegate",
    "do",
    "double",
    "else",
    "enum",
    "event",
    "explicit",
    "extern",
    "false",
    "finally",
    "fixed",
    "float",
    "for",
    "foreach",
    "goto",
    "if",
    "implicit",
    "in",
    "int",
    "interface",
    "internal",
    "is",
    "lock",
    "long",
    "nameof",
    "namespace",
    "new",
    "null",
    "object",
    "operator",
    "out",
    "override",
    "params",
    "private",
    "protected",
    "public",
    "readonly",
    "record",
    "ref",
    "return",
    "sbyte",
    "sealed",
    "short",
    "sizeof",
    "static",
    "string",
    "struct",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "uint",
    "ulong",
    "unchecked",
    "unsafe",
    "ushort",
    "using",
    "var",
    "virtual",
    "void",
    "volatile",
    "when",
    "while",
    "with",
    "yield",
];

/// Calls `emit` for each run of `code`, in order and without gaps.
pub fn tokenize(code: &str, mut emit: impl FnMut(Token, &str)) {
    let mut rest = code;
    // The last run that was not whitespace, to tell `new Foo()` and `foo.Bar` apart.
    let mut previous = "";
    while let Some(first) = rest.chars().next() {
        let (token, len) = if rest.starts_with("//") {
            (Token::Comment, rest.find('\n').unwrap_or(rest.len()))
        } else if let Some(comment) = rest.strip_prefix("/*") {
            let end = comment.find("*/").map_or(rest.len(), |end| end + 4);
            (Token::Comment, end)
        } else if let Some(len) = string_len(rest) {
            (Token::String, len)
        } else if first == '\'' {
            (Token::String, 1 + quoted_len(&rest[1..], '\''))
        } else if first.is_ascii_digit() {
            (Token::Number, number_len(rest))
        } else if is_word(first) || (first == '@' && rest[1..].starts_with(is_word)) {
            let start = first.len_utf8();
            let end = rest[start..].find(|c| !is_word(c));
            let len = end.map_or(rest.len(), |end| start + end);
            (word_token(&rest[..len], previous, &rest[len..]), len)
        } else {
            (Token::Plain, first.len_utf8())
        };
        let (run, tail) = rest.split_at(len);
        emit(token, run);
        if !run.trim().is_empty() && token != Token::Comment {
            previous = run;
        }
        rest = tail;
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn word_token(word: &str, previous: &str, after: &str) -> Token {
    if KEYWORDS.binary_search(&word).is_ok() {
        Token::Keyword
    } else if previous != "new" && is_call(after) {
        Token::Method
    } else if previous != "." && word.starts_with(char::is_uppercase) {
        Token::Type
    } else {
        Token::Plain
    }
}

/// Whether what follows a name makes it a call: `(...)` or `<T>(...)`.
fn is_call(after: &str) -> bool {
    let mut after = after.trim_start();
    if let Some(arguments) = after.strip_prefix('<') {
        let mut depth = 1;
        let end = arguments.char_indices().find_map(|(i, c)| {
            match c {
                '<' => depth += 1,
                '>' => depth -= 1,
                c if is_word(c) || " ,.?[]".contains(c) => {}
                _ => return Some(None),
            }
            (depth == 0).then_some(Some(i + 1))
        });
        match end.flatten() {
            Some(end) => after = arguments[end..].trim_start(),
            None => return false,
        }
    }
    after.starts_with('(')
}

fn number_len(text: &str) -> usize {
    let hex = text.starts_with("0x") || text.starts_with("0X");
    let mut previous = '0';
    let end = text.char_indices().find(|&(i, c)| {
        let part = is_word(c)
            // Not the dot of a method call, as in `5.ToString()`.
            || (c == '.' && text[i + 1..].starts_with(|c: char| c.is_ascii_digit()))
            || (!hex && "+-".contains(c) && matches!(previous, 'e' | 'E'));
        previous = c;
        !part
    });
    end.map_or(text.len(), |(i, _)| i)
}

/// The length of the string literal that `text` starts with, if it does start with one.
fn string_len(text: &str) -> Option<usize> {
    let prefix = text.find(|c| c != '$' && c != '@').unwrap_or(text.len());
    let body = &text[prefix..];
    let quotes = body.bytes().take_while(|&b| b == b'"').count();
    let verbatim = text[..prefix].contains('@');
    let interpolated = text[..prefix].contains('$');

    let len = match quotes {
        0 => return None,
        3.. if !verbatim => {
            let closing = &body[..quotes];
            let content = &body[quotes..];
            content
                .find(closing)
                .map_or(body.len(), |end| end + 2 * quotes)
        }
        _ if interpolated => 1 + interpolated_len(&body[1..], verbatim),
        _ if verbatim => 1 + verbatim_len(&body[1..]),
        _ => 1 + quoted_len(&body[1..], '"'),
    };
    Some(prefix + len)
}

/// Up to and including the closing quote. A line break ends an unfinished literal.
fn quoted_len(text: &str, quote: char) -> usize {
    let mut escaped = false;
    for (i, c) in text.char_indices() {
        match c {
            '\n' => return i,
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            c if c == quote => return i + 1,
            _ => {}
        }
    }
    text.len()
}

/// Verbatim strings span lines, and escape a quote by doubling it.
fn verbatim_len(text: &str) -> usize {
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if c == '"' && chars.next_if(|&(_, next)| next == '"').is_none() {
            return i + 1;
        }
    }
    text.len()
}

/// Like the two above, but the expressions in `{...}` can contain strings of their own.
fn interpolated_len(text: &str, verbatim: bool) -> usize {
    let mut depth = 0_usize;
    let mut i = 0;
    while let Some(c) = text[i..].chars().next() {
        let rest = &text[i..];
        i += match c {
            '\n' if !verbatim => return i,
            '{' if depth == 0 && rest.starts_with("{{") => 2,
            '{' => {
                depth += 1;
                1
            }
            '}' => {
                depth = depth.saturating_sub(1);
                1
            }
            '"' if verbatim && rest.starts_with("\"\"") => 2,
            '"' if depth == 0 => return i + 1,
            '\\' if depth == 0 && !verbatim => {
                1 + rest[1..]
                    .chars()
                    .next()
                    .filter(|&c| c != '\n')
                    .map_or(0, char::len_utf8)
            }
            '"' | '$' | '@' if depth > 0 => string_len(rest).unwrap_or(1),
            c => c.len_utf8(),
        };
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[track_caller]
    fn check(code: &str, expected: &[(Token, &str)]) {
        let mut runs = Vec::new();
        tokenize(code, |token, run| {
            if token != Token::Plain {
                runs.push((token, run.to_owned()));
            }
        });
        let runs: Vec<_> = runs.iter().map(|(t, run)| (*t, run.as_str())).collect();
        assert_eq!(runs, expected, "{code}");
    }

    #[test]
    fn keywords_are_sorted_for_binary_search() {
        assert!(KEYWORDS.is_sorted());
    }

    #[test]
    fn tokenizes_typical_configuration() {
        use Token::{Comment, Keyword, Method, Number, String, Type};
        check(
            "var version = ServerVersion.AutoDetect(cs); // MySQL",
            &[
                (Keyword, "var"),
                (Type, "ServerVersion"),
                (Method, "AutoDetect"),
                (Comment, "// MySQL"),
            ],
        );
        check(
            "optionsBuilder.UseNpgsql(\"Host=x\", o => o.CommandTimeout(30));",
            &[
                (Method, "UseNpgsql"),
                (String, "\"Host=x\""),
                (Method, "CommandTimeout"),
                (Number, "30"),
            ],
        );
        check(
            "x.Use<Foo, Bar<int>>(new Version(8, 0), Env.Name);",
            &[
                (Method, "Use"),
                (Type, "Foo"),
                (Type, "Bar"),
                (Keyword, "int"),
                (Keyword, "new"),
                (Type, "Version"),
                (Number, "8"),
                (Number, "0"),
                (Type, "Env"),
            ],
        );
        check("a < b && c > (d)", &[]);
    }

    #[test]
    fn knows_every_kind_of_string() {
        for string in [
            r#""""#,
            r#""a\"b\\""#,
            r#"@"C:\db\""x""""#,
            "@\"one\ntwo\"",
            r#"$"Host={host};{{x}}""#,
            r#"$"{map["key"]}\"""#,
            r#"$@"C:\{name}""q""""#,
            r#"@$"{a}""#,
            "\"\"\"\n  Data \"Source\"\n  \"\"\"",
            "$$\"\"\"{{x}} \"y\" \"\"\"",
            r"'\''",
        ] {
            check(
                &format!("{string};null"),
                &[(Token::String, string), (Token::Keyword, "null")],
            );
        }
    }

    #[test]
    fn an_unfinished_string_ends_with_the_line() {
        for string in ["\"abc", "\"abc\\", "$\"{a", "$\"{\"", "'"] {
            check(
                &format!("{string}\nnull"),
                &[(Token::String, string), (Token::Keyword, "null")],
            );
        }
    }

    #[test]
    fn numbers_and_comments() {
        use Token::{Comment, Method, Number};
        check("1_000.5e-3m", &[(Number, "1_000.5e-3m")]);
        check("0xFE-1", &[(Number, "0xFE"), (Number, "1")]);
        check("5.ToString()", &[(Number, "5"), (Method, "ToString")]);
        check("/* a\nb */ 1", &[(Comment, "/* a\nb */"), (Number, "1")]);
        check("/* open", &[(Comment, "/* open")]);
    }

    /// The editor requires the highlighted text to match what was typed, whatever that is.
    #[test]
    fn never_loses_text() {
        let pieces = [
            "\"", "\"\"\"", "$", "@", "{", "}", "\\", "\n", "'", "/*", "*/", "//", "ż", "Ł9", "1.",
            "e+", "<", ">", "(", "new ", "🦀", " ",
        ];
        for a in pieces {
            for b in pieces {
                for c in pieces {
                    for d in pieces {
                        let code = [a, b, c, d].concat();
                        let mut joined = String::new();
                        tokenize(&code, |_, run| {
                            assert!(!run.is_empty());
                            joined.push_str(run);
                        });
                        assert_eq!(joined, code);
                    }
                }
            }
        }
    }
}
