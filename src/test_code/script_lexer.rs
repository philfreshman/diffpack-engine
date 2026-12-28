#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TokenKind {
    Word,
    Punct,
    ConditionEnd,
    Literal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Token<'a> {
    pub kind: TokenKind,
    pub text: &'a str,
    pub first_line: usize,
    pub last_line: usize,
}

pub(super) const MEMBER_ACCESS: &str = ".";
pub(super) const SUBSTITUTION_OPEN: &str = "${";

const HASHBANG: &str = "#!";
const LINE_COMMENT: &str = "//";
const BLOCK_COMMENT_OPEN: &str = "/*";
const BLOCK_COMMENT_CLOSE: &str = "*/";
const JSX_TAG_END: &str = "/>";
const WINDOWS_LINE_END: &str = "\r\n";
const LINE_TERMINATORS: [char; 4] = ['\n', '\r', '\u{2028}', '\u{2029}'];
const BYTE_ORDER_MARK: char = '\u{feff}';
const STEP_OPERATORS: [&str; 2] = ["++", "--"];
const NEGATION: &str = "!";

const CONDITION_KEYWORDS: [&str; 4] = ["if", "while", "for", "with"];
const KEYWORDS_BEFORE_A_VALUE: [&str; 15] = [
    "return",
    "typeof",
    "case",
    "in",
    "of",
    "delete",
    "void",
    "throw",
    "new",
    "else",
    "do",
    "default",
    "instanceof",
    "yield",
    "await",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bracket {
    Round,
    Condition,
    Square,
    Curly,
    Substitution,
}

impl Bracket {
    fn closer(self) -> char {
        match self {
            Bracket::Round | Bracket::Condition => ')',
            Bracket::Square => ']',
            Bracket::Curly | Bracket::Substitution => '}',
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slash {
    StartsRegex,
    Divides,
}

#[derive(Debug, Clone, Copy)]
struct Position {
    at: usize,
    line: usize,
}

struct Lexer<'a> {
    source: &'a str,
    position: Position,
    open_brackets: Vec<Bracket>,
    tokens: Vec<Token<'a>>,
}

pub(super) fn tokenize(source: &str) -> Option<Vec<Token<'_>>> {
    if has_lone_carriage_return(source) {
        return None;
    }
    let mut lexer = Lexer {
        source,
        position: Position { at: 0, line: 0 },
        open_brackets: Vec::new(),
        tokens: Vec::new(),
    };

    if lexer.is_at(HASHBANG) {
        lexer.skip_line();
    }
    while let Some(next) = lexer.peek() {
        lexer.read_token(next)?;
    }

    lexer.open_brackets.is_empty().then_some(lexer.tokens)
}

fn has_lone_carriage_return(source: &str) -> bool {
    source.matches('\r').count() != source.matches(WINDOWS_LINE_END).count()
}

fn is_space(char: char) -> bool {
    char.is_whitespace() || char == BYTE_ORDER_MARK
}

fn is_line_terminator(char: char) -> bool {
    LINE_TERMINATORS.contains(&char)
}

fn is_word_part(char: char) -> bool {
    char.is_alphanumeric() || matches!(char, '_' | '$' | '#')
}

fn is_number_part(char: char) -> bool {
    is_word_part(char) || char == '.'
}

fn keyword_at_end<'a>(tokens: &[Token<'a>]) -> Option<&'a str> {
    let (last, before) = tokens.split_last()?;
    let is_member = before
        .last()
        .is_some_and(|token| token.text == MEMBER_ACCESS);
    (last.kind == TokenKind::Word && !is_member).then_some(last.text)
}

fn ends_with_keyword_of(tokens: &[Token], keywords: &[&str]) -> bool {
    keyword_at_end(tokens).is_some_and(|keyword| keywords.contains(&keyword))
}

fn slash_after(tokens: &[Token]) -> Option<Slash> {
    let negations = tokens
        .iter()
        .rev()
        .take_while(|token| token.text == NEGATION)
        .count();
    let (operand, negations) = tokens.split_at(tokens.len() - negations);

    let Some(previous) = operand.last() else {
        return Some(Slash::StartsRegex);
    };
    if negations
        .first()
        .is_some_and(|negation| negation.first_line != previous.last_line)
    {
        return Some(Slash::StartsRegex);
    }

    match previous.kind {
        TokenKind::Literal => Some(Slash::Divides),
        TokenKind::ConditionEnd => Some(Slash::StartsRegex),
        TokenKind::Word if ends_with_keyword_of(operand, &KEYWORDS_BEFORE_A_VALUE) => {
            Some(Slash::StartsRegex)
        }
        TokenKind::Word => Some(Slash::Divides),
        TokenKind::Punct => match previous.text {
            "}" | "<" => None,
            ")" | "]" | "++" | "--" => Some(Slash::Divides),
            _ => Some(Slash::StartsRegex),
        },
    }
}

impl<'a> Lexer<'a> {
    fn rest(&self) -> &'a str {
        self.source.get(self.position.at..).unwrap_or_default()
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn is_at(&self, text: &str) -> bool {
        self.rest().starts_with(text)
    }

    fn advance(&mut self) {
        let Some(next) = self.peek() else { return };
        if next == '\n' {
            self.position.line += 1;
        }
        self.position.at += next.len_utf8();
    }

    fn skip(&mut self, text: &str) {
        self.position.at += text.len();
    }

    fn skip_while(&mut self, test: impl Fn(char) -> bool) {
        while self.peek().is_some_and(&test) {
            self.advance();
        }
    }

    fn skip_line(&mut self) {
        self.skip_while(|char| !is_line_terminator(char));
    }

    fn skip_escape(&mut self) {
        self.advance();
        if self.is_at(WINDOWS_LINE_END) {
            self.advance();
        }
        self.advance();
    }

    fn push(&mut self, kind: TokenKind, start: Position) {
        self.tokens.push(Token {
            kind,
            text: self
                .source
                .get(start.at..self.position.at)
                .unwrap_or_default(),
            first_line: start.line,
            last_line: self.position.line,
        });
    }

    fn read_token(&mut self, next: char) -> Option<()> {
        if is_space(next) {
            self.advance();
        } else if self.is_at(LINE_COMMENT) {
            self.skip_line();
        } else if self.is_at(BLOCK_COMMENT_OPEN) {
            self.skip_block_comment()?;
        } else if next.is_ascii_digit() {
            self.read_run(TokenKind::Literal, is_number_part);
        } else if is_word_part(next) {
            self.read_run(TokenKind::Word, is_word_part);
        } else {
            match next {
                '"' | '\'' => self.read_string(next)?,
                '`' => self.open_template()?,
                '/' => self.read_slash()?,
                '(' if ends_with_keyword_of(&self.tokens, &CONDITION_KEYWORDS) => {
                    self.open_bracket(Bracket::Condition)
                }
                '(' => self.open_bracket(Bracket::Round),
                '[' => self.open_bracket(Bracket::Square),
                '{' => self.open_bracket(Bracket::Curly),
                ')' | ']' | '}' => self.close_bracket(next)?,
                _ => self.read_operator(),
            }
        }
        Some(())
    }

    fn skip_block_comment(&mut self) -> Option<()> {
        self.skip(BLOCK_COMMENT_OPEN);
        while !self.is_at(BLOCK_COMMENT_CLOSE) {
            self.peek()?;
            self.advance();
        }
        self.skip(BLOCK_COMMENT_CLOSE);
        Some(())
    }

    fn read_run(&mut self, kind: TokenKind, is_part: impl Fn(char) -> bool) {
        let start = self.position;
        self.skip_while(is_part);
        self.push(kind, start);
    }

    fn read_operator(&mut self) {
        let start = self.position;
        match STEP_OPERATORS.iter().find(|step| self.is_at(step)) {
            Some(step) => self.skip(step),
            None => self.advance(),
        }
        self.push(TokenKind::Punct, start);
    }

    fn open_bracket(&mut self, bracket: Bracket) {
        self.open_brackets.push(bracket);
        self.read_operator();
    }

    fn close_bracket(&mut self, closer: char) -> Option<()> {
        let bracket = self.open_brackets.pop()?;
        if bracket.closer() != closer {
            return None;
        }

        let start = self.position;
        self.advance();
        match bracket {
            Bracket::Condition => self.push(TokenKind::ConditionEnd, start),
            _ => self.push(TokenKind::Punct, start),
        }
        if bracket == Bracket::Substitution {
            self.read_template(start)?;
        }
        Some(())
    }

    fn read_string(&mut self, quote: char) -> Option<()> {
        let start = self.position;
        self.advance();
        loop {
            match self.peek()? {
                next if next == quote => break,
                '\\' => self.skip_escape(),
                next if is_line_terminator(next) => return None,
                _ => self.advance(),
            }
        }
        self.advance();
        self.push(TokenKind::Literal, start);
        Some(())
    }

    fn open_template(&mut self) -> Option<()> {
        let start = self.position;
        self.advance();
        self.read_template(start)
    }

    fn read_template(&mut self, start: Position) -> Option<()> {
        while !self.is_at(SUBSTITUTION_OPEN) {
            match self.peek()? {
                '`' => {
                    self.advance();
                    self.push(TokenKind::Literal, start);
                    return Some(());
                }
                '\\' => self.skip_escape(),
                _ => self.advance(),
            }
        }

        self.skip(SUBSTITUTION_OPEN);
        self.open_brackets.push(Bracket::Substitution);
        self.tokens.push(Token {
            kind: TokenKind::Punct,
            text: SUBSTITUTION_OPEN,
            first_line: start.line,
            last_line: self.position.line,
        });
        Some(())
    }

    fn read_slash(&mut self) -> Option<()> {
        let slash = slash_after(&self.tokens)?;
        if self.is_at(JSX_TAG_END) && self.could_end_a_jsx_tag(slash) {
            return None;
        }
        match slash {
            Slash::StartsRegex => self.read_regex()?,
            Slash::Divides => self.read_operator(),
        }
        Some(())
    }

    fn could_end_a_jsx_tag(&self, slash: Slash) -> bool {
        slash == Slash::Divides
            || self
                .tokens
                .last()
                .is_some_and(|previous| previous.kind == TokenKind::Word || previous.text == ">")
    }

    fn read_regex(&mut self) -> Option<()> {
        let start = self.position;
        let mut in_class = false;
        self.advance();
        loop {
            match self.peek()? {
                '/' if !in_class => break,
                next if is_line_terminator(next) => return None,
                '\\' => self.skip_escape(),
                next => {
                    in_class = next == '[' || (in_class && next != ']');
                    self.advance();
                }
            }
        }
        self.advance();
        self.skip_while(is_word_part);
        self.push(TokenKind::Literal, start);
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(source: &str) -> Option<Vec<&str>> {
        tokenize(source).map(|tokens| tokens.into_iter().map(|token| token.text).collect())
    }

    #[test]
    fn splits_words_numbers_and_punctuation() {
        assert_eq!(
            texts("$a.#b = 1.5e3 + c++"),
            Some(vec!["$a", ".", "#b", "=", "1.5e3", "+", "c", "++"])
        );
    }

    #[test]
    fn reads_a_literal_whole() {
        assert_eq!(
            texts(r#"["a\"", 'b', `c`, /[/]d/gi]"#),
            Some(vec![
                "[", r#""a\"""#, ",", "'b'", ",", "`c`", ",", "/[/]d/gi", "]"
            ])
        );
    }

    #[test]
    fn resumes_a_template_after_its_substitution() {
        assert_eq!(
            texts("`a${b}c${d}e` / 2"),
            Some(vec!["${", "b", "}", "${", "d", "}", "}e`", "/", "2"])
        );
    }

    #[test]
    fn a_token_knows_the_lines_it_spans() {
        let lines: Vec<(usize, usize)> = tokenize("a\n/*\n*/ `\n` b")
            .expect("the source is readable")
            .into_iter()
            .map(|token| (token.first_line, token.last_line))
            .collect();
        assert_eq!(lines, [(0, 0), (2, 3), (3, 3)]);
    }

    #[test]
    fn gives_up_on_input_that_breaks_off_without_panicking() {
        for source in [
            "'", "\"\\", "`", "`${", "`\\", "/*", "/", "/[", "/\\", "(", "é'",
        ] {
            assert_eq!(texts(source), None, "{source}");
        }
    }
}
