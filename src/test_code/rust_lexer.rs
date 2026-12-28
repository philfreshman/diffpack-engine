#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TokenKind {
    Word,
    Punct,
    Literal,
    Doc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Token<'a> {
    pub kind: TokenKind,
    pub text: &'a str,
    pub line: usize,
    pub comment_line: Option<usize>,
}

impl Token<'_> {
    pub fn first_line(&self) -> usize {
        self.comment_line.unwrap_or(self.line)
    }
}

const RAW_STRING_PREFIXES: [&str; 3] = ["r", "br", "cr"];
const STRING_PREFIXES: [&str; 2] = ["b", "c"];
const RAW_IDENTIFIER_PREFIX: &str = "r";
pub(super) const RAW_IDENTIFIER_MARK: &str = "r#";
const STRING_LITERAL: &str = "\"\"";
const CHAR_LITERAL: &str = "''";
const LINE_DOC: &str = "///";
const BLOCK_DOC: &str = "/**";

#[derive(Debug, Clone, Copy)]
struct CommentRun {
    start: usize,
    end: usize,
}

struct Cursor<'a> {
    source: &'a str,
    at: usize,
    line: usize,
    comments: Option<CommentRun>,
    tokens: Vec<Token<'a>>,
}

pub(super) fn tokenize(source: &str) -> Vec<Token<'_>> {
    let mut cursor = Cursor {
        source,
        at: 0,
        line: 0,
        comments: None,
        tokens: Vec::new(),
    };

    while !cursor.at_end() {
        cursor.read_token();
    }

    cursor.tokens
}

fn is_word_start(char: char) -> bool {
    char.is_alphabetic() || char == '_'
}

fn is_word_part(char: char) -> bool {
    char.is_alphanumeric() || char == '_'
}

impl<'a> Cursor<'a> {
    fn rest(&self) -> &'a str {
        self.source.get(self.at..).unwrap_or_default()
    }

    fn at_end(&self) -> bool {
        self.rest().is_empty()
    }

    fn peek(&self, offset: usize) -> Option<char> {
        self.rest().chars().nth(offset)
    }

    fn peek_is(&self, offset: usize, expected: char) -> bool {
        self.peek(offset) == Some(expected)
    }

    fn peek_matches(&self, test: impl Fn(char) -> bool) -> bool {
        self.peek(0).is_some_and(test)
    }

    fn skip(&mut self, count: usize) {
        for char in self.rest().chars().take(count) {
            self.at += char.len_utf8();
        }
    }

    fn advance(&mut self) {
        if self.peek_is(0, '\n') {
            self.line += 1;
        }
        self.skip(1);
    }

    fn push(&mut self, kind: TokenKind, text: &'a str, line: usize) {
        let comment_line = self
            .comments
            .take()
            .filter(|comments| comments.end + 1 >= line)
            .map(|comments| comments.start);
        self.tokens.push(Token {
            kind,
            text,
            line,
            comment_line,
        });
    }

    fn note_comment(&mut self, start: usize) {
        if self.tokens.last().is_some_and(|token| token.line == start) {
            self.comments = None;
            return;
        }
        let end = self.line;
        self.comments = Some(match self.comments {
            Some(run) if run.end + 1 >= start => CommentRun {
                start: run.start,
                end,
            },
            _ => CommentRun { start, end },
        });
    }

    fn slice_from(&self, start: usize) -> &'a str {
        self.source.get(start..self.at).unwrap_or_default()
    }

    fn read_token(&mut self) {
        let Some(char) = self.peek(0) else { return };

        if char.is_whitespace() {
            self.skip_whitespace();
        } else if char == '/' && self.peek_is(1, '/') {
            self.read_line_comment();
        } else if char == '/' && self.peek_is(1, '*') {
            self.read_block_comment();
        } else if char == '"' {
            self.read_string(self.line);
        } else if char == '\'' {
            self.read_quote();
        } else if is_word_start(char) {
            self.read_word();
        } else if char.is_ascii_digit() {
            self.read_number();
        } else {
            let start = self.at;
            self.skip(1);
            let text = self.slice_from(start);
            self.push(TokenKind::Punct, text, self.line);
        }
    }

    fn skip_whitespace(&mut self) {
        while self.peek_matches(char::is_whitespace) {
            self.advance();
        }
    }

    fn read_line_comment(&mut self) {
        let start = self.line;
        let is_doc = self.peek_is(2, '/') && !self.peek_is(3, '/');
        if is_doc {
            self.push(TokenKind::Doc, LINE_DOC, start);
        }

        while !self.at_end() && !self.peek_is(0, '\n') {
            self.skip(1);
        }
        if !is_doc {
            self.note_comment(start);
        }
    }

    fn read_block_comment(&mut self) {
        let start = self.line;
        let is_doc = self.peek_is(2, '*') && !self.peek_is(3, '*') && !self.peek_is(3, '/');
        if is_doc {
            self.push(TokenKind::Doc, BLOCK_DOC, start);
        }

        let mut depth = 0usize;
        while !self.at_end() {
            if self.peek_is(0, '/') && self.peek_is(1, '*') {
                depth += 1;
                self.skip(2);
            } else if self.peek_is(0, '*') && self.peek_is(1, '/') {
                self.skip(2);
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    break;
                }
            } else {
                self.advance();
            }
        }
        if !is_doc {
            self.note_comment(start);
        }
    }

    fn read_string(&mut self, line: usize) {
        self.skip(1);
        while !self.at_end() && !self.peek_is(0, '"') {
            if self.peek_is(0, '\\') {
                self.skip(1);
            }
            self.advance();
        }
        self.skip(1);
        self.push(TokenKind::Literal, STRING_LITERAL, line);
    }

    fn read_raw_string(&mut self, line: usize) {
        let mut hashes = 0;
        while self.peek_is(0, '#') {
            hashes += 1;
            self.skip(1);
        }
        let terminator = format!("\"{}", "#".repeat(hashes));
        self.skip(1);

        while !self.at_end() && !self.rest().starts_with(&terminator) {
            self.advance();
        }
        self.skip(terminator.chars().count());
        self.push(TokenKind::Literal, STRING_LITERAL, line);
    }

    fn read_quote(&mut self) {
        let line = self.line;

        if self.is_char_literal() {
            self.skip(1);
            if self.peek_is(0, '\\') {
                self.skip(2);
            }
            while !self.at_end() && !self.peek_is(0, '\'') {
                self.skip(1);
            }
            self.skip(1);
            self.push(TokenKind::Literal, CHAR_LITERAL, line);
            return;
        }

        self.skip(1);
        self.read_word();
    }

    fn is_char_literal(&self) -> bool {
        self.peek_is(1, '\\') || self.peek_is(2, '\'')
    }

    fn take_word(&mut self) -> &'a str {
        let start = self.at;
        while self.peek_matches(is_word_part) {
            self.skip(1);
        }
        self.slice_from(start)
    }

    fn read_word(&mut self) {
        let line = self.line;
        let start = self.at;
        let word = self.take_word();
        let is_string_prefix = STRING_PREFIXES.contains(&word);

        if RAW_STRING_PREFIXES.contains(&word) && self.is_raw_string_ahead() {
            self.read_raw_string(line);
        } else if is_string_prefix && self.peek_is(0, '"') {
            self.read_string(line);
        } else if is_string_prefix && self.peek_is(0, '\'') {
            self.read_quote();
        } else if word == RAW_IDENTIFIER_PREFIX && self.peek_is(0, '#') {
            self.skip(1);
            self.take_word();
            let raw_identifier = self.slice_from(start);
            self.push(TokenKind::Word, raw_identifier, line);
        } else if !word.is_empty() {
            self.push(TokenKind::Word, word, line);
        }
    }

    fn is_raw_string_ahead(&self) -> bool {
        let after_hashes = self.rest().trim_start_matches('#');
        after_hashes.starts_with('"')
    }

    fn read_number(&mut self) {
        let line = self.line;
        let number = self.take_word();
        self.push(TokenKind::Literal, number, line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(source: &str) -> Vec<&str> {
        tokenize(source)
            .into_iter()
            .map(|token| token.text)
            .collect()
    }

    #[test]
    fn splits_words_punctuation_and_literals() {
        assert_eq!(
            texts("let x = \"a}\" + 'b';"),
            ["let", "x", "=", "\"\"", "+", "''", ";"]
        );
    }

    #[test]
    fn keeps_doc_comments_and_drops_plain_ones() {
        let kinds: Vec<TokenKind> =
            tokenize("/// doc\n// plain\n//// rule\n/** block */ /* plain */")
                .into_iter()
                .map(|token| token.kind)
                .collect();
        assert_eq!(kinds, [TokenKind::Doc, TokenKind::Doc]);
    }

    #[test]
    fn numbers_tokens_by_their_line() {
        let lines: Vec<usize> = tokenize("a\n\"x\ny\" b\n/* \n */ c")
            .into_iter()
            .map(|token| token.line)
            .collect();
        assert_eq!(lines, [0, 1, 2, 4]);
    }

    #[test]
    fn reads_a_lifetime_as_a_name() {
        assert_eq!(texts("&'a str"), ["&", "a", "str"]);
    }

    #[test]
    fn reads_a_raw_identifier_whole() {
        assert_eq!(texts("r#match"), ["r#match"]);
    }

    #[test]
    fn reads_a_char_beyond_the_basic_plane_as_one_char() {
        assert_eq!(texts("'😀' x"), ["''", "x"]);
    }

    #[test]
    fn reads_words_and_punctuation_beyond_ascii() {
        assert_eq!(texts("größe → ü"), ["größe", "→", "ü"]);
    }

    #[test]
    fn a_comment_directly_above_a_token_starts_it() {
        let tokens = tokenize("// one\n/* two */\n// three\nfn x() {}");
        assert_eq!(tokens[0].first_line(), 0);
        assert_eq!(tokens[1].first_line(), 3);
    }

    #[test]
    fn a_comment_after_a_blank_line_does_not_start_the_next_token() {
        let tokens = tokenize("// banner\n\nfn x() {}");
        assert_eq!(tokens[0].first_line(), 2);
    }

    #[test]
    fn a_comment_after_a_token_does_not_start_it() {
        let tokens = tokenize("a // trailing\nb");
        assert_eq!(tokens[1].first_line(), 1);
    }

    #[test]
    fn an_unterminated_string_or_comment_ends_the_file_without_panicking() {
        for source in [
            "\"open", "r#\"open", "/* open", "'", "b'", "r#", "#[", "'\\", "\"\\", "'é",
        ] {
            tokenize(source);
        }
    }
}
