//! Shell-style globs over repository paths, as `fnmatch.fnmatchcase` matches them.
//!
//! The contract (`docs/audit.md`): matching is case-sensitive on every platform, `/` is
//! an ordinary character so `*` matches it, `?` matches any one character, `[...]` and
//! `[!...]` are sets with ranges, and a `[` without its `]` is a literal. A set is read
//! the way Python 3.15 translates it to a regular expression, including how it drops a
//! reversed range and where a `-` is literal.

#[derive(Clone, Debug, PartialEq, Eq)]
enum Token {
    /// `*`, any run of characters.
    Star,
    /// `?`, or a set that excludes nothing.
    Any,
    Literal(char),
    /// A set whose every range was reversed: it matches nothing.
    Nothing,
    Set {
        negated: bool,
        ranges: Vec<(char, char)>,
    },
}

/// A compiled glob; build it once for a pattern matched against many paths.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Glob {
    tokens: Vec<Token>,
}

impl Glob {
    pub fn new(pattern: &str) -> Self {
        Glob {
            tokens: translate(&pattern.chars().collect::<Vec<_>>()),
        }
    }

    /// `fnmatch.fnmatchcase(name, pattern)`.
    pub fn matches(&self, name: &str) -> bool {
        let name: Vec<char> = name.chars().collect();
        matches_from(&self.tokens, &name)
    }
}

/// `fnmatch.fnmatchcase(name, pattern)`.
pub fn fnmatchcase(name: &str, pattern: &str) -> bool {
    Glob::new(pattern).matches(name)
}

/// `fnmatch._translate`, producing tokens instead of expression source.
fn translate(pattern: &[char]) -> Vec<Token> {
    let mut tokens = Vec::new();
    let length = pattern.len();
    let mut i = 0;
    while i < length {
        let character = pattern[i];
        i += 1;
        match character {
            '*' => {
                if tokens.last() != Some(&Token::Star) {
                    tokens.push(Token::Star);
                }
                while i < length && pattern[i] == '*' {
                    i += 1;
                }
            }
            '?' => tokens.push(Token::Any),
            '[' => {
                let mut j = i;
                if j < length && pattern[j] == '!' {
                    j += 1;
                }
                if j < length && pattern[j] == ']' {
                    j += 1;
                }
                while j < length && pattern[j] != ']' {
                    j += 1;
                }
                if j >= length {
                    tokens.push(Token::Literal('['));
                } else {
                    tokens.push(set(pattern, i, j));
                    i = j + 1;
                }
            }
            other => tokens.push(Token::Literal(other)),
        }
    }
    tokens
}

/// One set member of the expression `fnmatch` builds: a character the expression
/// escaped is literal whatever it is; an unescaped `-` between two members is a range.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Member {
    Escaped(char),
    Plain(char),
}

/// The set `pattern[start..end]` (between `[` and `]`), as `fnmatch` translates it.
fn set(pattern: &[char], start: usize, end: usize) -> Token {
    let stuff = &pattern[start..end];
    let mut members: Vec<Member> = Vec::new();
    if !stuff.contains(&'-') {
        members.extend(stuff.iter().map(|&c| plain_or_escaped(c)));
    } else {
        // Split at each `-` that can delimit a range, then drop the ranges that run
        // backwards, joining their neighbours, as `fnmatch` does.
        let mut chunks: Vec<Vec<char>> = Vec::new();
        let mut i = start;
        let mut k = if pattern[i] == '!' { i + 2 } else { i + 1 };
        while let Some(found) = (k..end).find(|&index| pattern[index] == '-') {
            chunks.push(pattern[i..found].to_vec());
            i = found + 1;
            k = found + 3;
        }
        let chunk = pattern[i..end].to_vec();
        if chunk.is_empty() {
            chunks
                .last_mut()
                .expect("a chunk before the last '-'")
                .push('-');
        } else {
            chunks.push(chunk);
        }
        for k in (1..chunks.len()).rev() {
            let (Some(&last), Some(&first)) = (chunks[k - 1].last(), chunks[k].first()) else {
                // Python would index an empty chunk here and raise. An exhaustive search
                // of every set of up to seven characters from `abc-!]` reaches neither
                // this nor a reversed range in the expression, so neither is a verdict.
                return Token::Nothing;
            };
            if last > first {
                let tail = chunks.remove(k);
                chunks[k - 1].pop();
                chunks[k - 1].extend_from_slice(&tail[1..]);
            }
        }
        for (index, chunk) in chunks.iter().enumerate() {
            if index > 0 {
                members.push(Member::Plain('-'));
            }
            members.extend(chunk.iter().map(|&c| {
                if c == '-' {
                    Member::Escaped('-')
                } else {
                    plain_or_escaped(c)
                }
            }));
        }
    }
    if members.is_empty() {
        return Token::Nothing;
    }
    if members == [Member::Plain('!')] {
        return Token::Any;
    }
    let negated = members[0] == Member::Plain('!');
    let body = if negated { &members[1..] } else { &members[..] };
    Token::Set {
        negated,
        ranges: ranges(body),
    }
}

/// Characters the expression escapes inside a set: the backslash, and the operators
/// of set syntax, which only ever stand for themselves here.
fn plain_or_escaped(character: char) -> Member {
    if matches!(character, '\\' | '&' | '~' | '|') {
        Member::Escaped(character)
    } else {
        Member::Plain(character)
    }
}

/// The ranges of a set body as Python's parser reads them: a member, an unescaped `-`
/// and another member make a range; a `-` with nothing after it is literal. The first
/// member is literal even when it is `^`, `[` or `]`, which the expression escapes or
/// places first.
fn ranges(body: &[Member]) -> Vec<(char, char)> {
    let value = |member: Member| match member {
        Member::Escaped(c) | Member::Plain(c) => c,
    };
    let mut ranges = Vec::new();
    let mut index = 0;
    while index < body.len() {
        let low = value(body[index]);
        if body.get(index + 1) == Some(&Member::Plain('-'))
            && let Some(&high) = body.get(index + 2)
        {
            ranges.push((low, value(high)));
            index += 3;
        } else {
            ranges.push((low, low));
            index += 1;
        }
    }
    ranges
}

fn token_matches(token: &Token, character: char) -> bool {
    match token {
        Token::Star => unreachable!("a star is matched by the caller"),
        Token::Any => true,
        Token::Literal(literal) => *literal == character,
        Token::Nothing => false,
        Token::Set { negated, ranges } => {
            ranges
                .iter()
                .any(|&(lo, hi)| lo <= character && character <= hi)
                != *negated
        }
    }
}

/// Whether the tokens match all of `name`. Every token but a star matches exactly one
/// character, so the earliest place the text after a star fits is never worse than a
/// later one, and one remembered star is enough.
fn matches_from(tokens: &[Token], name: &[char]) -> bool {
    let (mut t, mut n) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while n < name.len() {
        if t < tokens.len() && tokens[t] == Token::Star {
            star = Some((t, n));
            t += 1;
        } else if t < tokens.len() && token_matches(&tokens[t], name[n]) {
            t += 1;
            n += 1;
        } else if let Some((star_token, star_name)) = star {
            t = star_token + 1;
            n = star_name + 1;
            star = Some((star_token, star_name + 1));
        } else {
            return false;
        }
    }
    tokens[t..].iter().all(|token| *token == Token::Star)
}
