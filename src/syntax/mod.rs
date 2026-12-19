//! Small tokenizers for syntax highlighting. They split text into runs and never change it.

pub mod csharp;
pub mod sql;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token {
    Plain,
    Keyword,
    String,
    /// A quoted identifier in SQL.
    Identifier,
    Type,
    Method,
    Number,
    Comment,
}
