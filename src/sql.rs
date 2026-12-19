//! A small line-based SQL tokenizer for highlighting.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token {
    Plain,
    Keyword,
    String,
    Identifier,
    Number,
    Comment,
}

/// What a line starts inside of. Strings and block comments can span lines.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Normal,
    String,
    BlockComment,
}

const KEYWORDS: &[&str] = &[
    "ADD",
    "ALTER",
    "ALWAYS",
    "AND",
    "AS",
    "ASC",
    "BEGIN",
    "BIGINT",
    "BIT",
    "BLOB",
    "BOOLEAN",
    "BY",
    "BYTEA",
    "CASCADE",
    "CASE",
    "CHAR",
    "CHARACTER",
    "CHECK",
    "COLUMN",
    "COMMIT",
    "CONSTRAINT",
    "CREATE",
    "DATABASE",
    "DATE",
    "DATETIME",
    "DATETIME2",
    "DATETIMEOFFSET",
    "DECIMAL",
    "DECLARE",
    "DEFAULT",
    "DELETE",
    "DESC",
    "DO",
    "DOUBLE",
    "DROP",
    "ELSE",
    "ELSIF",
    "END",
    "EXEC",
    "EXECUTE",
    "EXISTS",
    "FALSE",
    "FLOAT",
    "FOR",
    "FOREIGN",
    "FROM",
    "FUNCTION",
    "GENERATED",
    "GO",
    "IDENTITY",
    "IF",
    "IN",
    "INDEX",
    "INSERT",
    "INT",
    "INTEGER",
    "INTO",
    "IS",
    "JOIN",
    "JSON",
    "JSONB",
    "KEY",
    "LANGUAGE",
    "LONGTEXT",
    "MAX",
    "NO",
    "NOT",
    "NULL",
    "NUMERIC",
    "NVARCHAR",
    "OFF",
    "ON",
    "OR",
    "PRECISION",
    "PRIMARY",
    "PROCEDURE",
    "REAL",
    "REFERENCES",
    "RENAME",
    "REPLACE",
    "RESTRICT",
    "RETURN",
    "RETURNS",
    "ROLLBACK",
    "ROWVERSION",
    "SCHEMA",
    "SELECT",
    "SEQUENCE",
    "SET",
    "SMALLINT",
    "START",
    "TABLE",
    "TEXT",
    "THEN",
    "TIME",
    "TIMESTAMP",
    "TO",
    "TRANSACTION",
    "TRIGGER",
    "TRUE",
    "TYPE",
    "UNION",
    "UNIQUE",
    "UNIQUEIDENTIFIER",
    "UPDATE",
    "USE",
    "USING",
    "UUID",
    "VALUES",
    "VARBINARY",
    "VARCHAR",
    "VARYING",
    "VIEW",
    "WHEN",
    "WHERE",
    "WITH",
    "WITHOUT",
    "ZONE",
];

/// Calls `emit` for each run of `line`, in order and without gaps, and returns the state after it.
pub fn tokenize(line: &str, state: State, mut emit: impl FnMut(Token, &str)) -> State {
    let mut rest = line;
    let mut take = |rest: &mut &str, len: usize, token| {
        let (run, tail) = rest.split_at(len.min(rest.len()));
        emit(token, run);
        *rest = tail;
    };

    match state {
        State::Normal => {}
        State::String => match closing_quote(rest, '\'') {
            Some(end) => take(&mut rest, end, Token::String),
            None => {
                take(&mut rest, usize::MAX, Token::String);
                return State::String;
            }
        },
        State::BlockComment => match rest.find("*/") {
            Some(end) => take(&mut rest, end + 2, Token::Comment),
            None => {
                take(&mut rest, usize::MAX, Token::Comment);
                return State::BlockComment;
            }
        },
    }

    while let Some(first) = rest.chars().next() {
        if rest.starts_with("--") {
            take(&mut rest, usize::MAX, Token::Comment);
        } else if rest.starts_with("/*") {
            let Some(end) = rest[2..].find("*/") else {
                take(&mut rest, usize::MAX, Token::Comment);
                return State::BlockComment;
            };
            take(&mut rest, end + 4, Token::Comment);
        } else if first == '\'' {
            let Some(end) = closing_quote(&rest[1..], '\'') else {
                take(&mut rest, usize::MAX, Token::String);
                return State::String;
            };
            take(&mut rest, end + 1, Token::String);
        } else if let Some(close) = match first {
            '"' => Some('"'),
            '`' => Some('`'),
            '[' => Some(']'),
            _ => None,
        } {
            let end = closing_quote(&rest[1..], close).map_or(rest.len(), |end| end + 1);
            take(&mut rest, end, Token::Identifier);
        } else if first.is_alphanumeric() || first == '_' {
            let end = rest
                .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                .unwrap_or(rest.len());
            let token = if first.is_ascii_digit() {
                Token::Number
            } else if KEYWORDS
                .binary_search(&rest[..end].to_ascii_uppercase().as_str())
                .is_ok()
            {
                Token::Keyword
            } else {
                Token::Plain
            };
            take(&mut rest, end, token);
        } else {
            take(&mut rest, first.len_utf8(), Token::Plain);
        }
    }
    State::Normal
}

/// The length up to and including the closing quote. Doubled quotes are escapes.
fn closing_quote(text: &str, quote: char) -> Option<usize> {
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if c == quote && chars.next_if(|&(_, next)| next == quote).is_none() {
            return Some(i + c.len_utf8());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(line: &str, state: State) -> (Vec<(Token, String)>, State) {
        let mut runs = Vec::new();
        let end = tokenize(line, state, |token, run| {
            if !run.trim().is_empty() {
                runs.push((token, run.to_owned()));
            }
        });
        (runs, end)
    }

    #[test]
    fn keywords_are_sorted_for_binary_search() {
        assert!(KEYWORDS.is_sorted());
    }

    #[test]
    fn tokenizes_a_statement() {
        let (runs, state) = tokens(r#"CREATE "a""b" x 12 'it''s' -- done"#, State::Normal);
        let expected = [
            (Token::Keyword, "CREATE"),
            (Token::Identifier, r#""a""b""#),
            (Token::Plain, "x"),
            (Token::Number, "12"),
            (Token::String, "'it''s'"),
            (Token::Comment, "-- done"),
        ];
        assert_eq!(runs, expected.map(|(token, run)| (token, run.to_owned())));
        assert_eq!(state, State::Normal);
    }

    #[test]
    fn strings_and_comments_span_lines() {
        assert_eq!(tokens("VALUES ('one", State::Normal).1, State::String);
        assert_eq!(tokens("two');", State::String).1, State::Normal);
        assert_eq!(tokens("/* one", State::Normal).1, State::BlockComment);
        assert_eq!(
            tokens("two */ GO", State::BlockComment).0[1].0,
            Token::Keyword
        );
    }

    #[test]
    fn never_loses_text() {
        for line in ["żółć 'ą' [x", "a/*b*/c", "'", "\"", "$$ é", ""] {
            for state in [State::Normal, State::String, State::BlockComment] {
                let mut joined = String::new();
                tokenize(line, state, |_, run| joined.push_str(run));
                assert_eq!(joined, line);
            }
        }
    }
}
