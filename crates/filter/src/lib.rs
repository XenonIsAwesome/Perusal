//! Wireshark-style expression language for filtering and sorting the file list.
use perusal_diff::FileStat;
use regex::Regex;
use std::cmp::Ordering;

#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    Num(f64),
    Str(String),
    Bool(bool),
}

impl Val {
    fn num(&self) -> f64 {
        match self {
            Val::Num(n) => *n,
            Val::Bool(b) => *b as u8 as f64,
            Val::Str(s) => s.parse().unwrap_or(0.0),
        }
    }
    fn truthy(&self) -> bool {
        match self {
            Val::Bool(b) => *b,
            Val::Num(n) => *n != 0.0,
            Val::Str(s) => !s.is_empty(),
        }
    }
    fn text(&self) -> String {
        match self {
            Val::Str(s) => s.clone(),
            Val::Num(n) => n.to_string(),
            Val::Bool(b) => b.to_string(),
        }
    }
}

#[derive(Debug, Clone)]
enum Tok {
    Num(f64),
    Str(String),
    Re(String),
    Id(String),
    Op(&'static str),
    LP,
    RP,
    Comma,
}

const OPS: [&str; 17] = [
    "&&", "||", "==", "!=", "<=", ">=", "<", ">", "+", "-", "*", "/", "%", "!", "~", "=", "?",
];

/// What kind of mistake a [`ParseError`] is (a stable name for tools).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    Empty,
    BadNumber,
    UnterminatedString,
    UnterminatedRegex,
    UnexpectedChar,
    InvalidRegex,
    UnknownField,
    UnknownFunction,
    ArgumentCount,
    UnexpectedEnd,
    UnexpectedToken,
    ExpectedParen,
    TooDeep,
}

impl ErrorKind {
    pub fn code(self) -> &'static str {
        match self {
            ErrorKind::Empty => "empty_expression",
            ErrorKind::BadNumber => "bad_number",
            ErrorKind::UnterminatedString => "unterminated_string",
            ErrorKind::UnterminatedRegex => "unterminated_regex",
            ErrorKind::UnexpectedChar => "unexpected_character",
            ErrorKind::InvalidRegex => "invalid_regex",
            ErrorKind::UnknownField => "unknown_field",
            ErrorKind::UnknownFunction => "unknown_function",
            ErrorKind::ArgumentCount => "argument_count",
            ErrorKind::UnexpectedEnd => "unexpected_end",
            ErrorKind::UnexpectedToken => "unexpected_token",
            ErrorKind::ExpectedParen => "expected_paren",
            ErrorKind::TooDeep => "too_deep",
        }
    }
}

/// A parse error and where it is. There are no lines: `column` is the 1-based character column in the expression and `length`
/// the number of characters that are wrong (at least 1; an error at the end points one column past it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub kind: ErrorKind,
    pub message: String,
    pub column: usize,
    pub length: usize,
    /// close field, function or operator names, best first
    pub suggestions: Vec<String>,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for ParseError {}

fn error(kind: ErrorKind, start: usize, length: usize, message: impl Into<String>) -> ParseError {
    ParseError {
        kind,
        message: message.into(),
        column: start + 1,
        length: length.max(1),
        suggestions: Vec::new(),
    }
}

/// Where a token is: the offset of its first character and its length, both in characters.
type Span = (usize, usize);

fn lex(src: &str) -> Result<(Vec<Tok>, Vec<Span>), ParseError> {
    let c: Vec<char> = src.chars().collect();
    let (mut i, mut out, mut spans) = (0, Vec::new(), Vec::new());
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        if ch.is_ascii_digit() {
            let s = i;
            while i < c.len() && (c[i].is_ascii_digit() || c[i] == '.') {
                i += 1;
            }
            out.push(Tok::Num(
                c[s..i].iter().collect::<String>().parse().map_err(|_| {
                    error(ErrorKind::BadNumber, s, i - s, format!("bad number at {s}"))
                })?,
            ));
        } else if ch.is_alphabetic() || ch == '_' {
            let s = i;
            while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_') {
                i += 1;
            }
            out.push(Tok::Id(c[s..i].iter().collect()));
        } else if ch == '"' {
            i += 1;
            let s = i;
            while i < c.len() && c[i] != '"' {
                i += 1;
            }
            if i >= c.len() {
                return Err(error(
                    ErrorKind::UnterminatedString,
                    s - 1,
                    c.len() - (s - 1),
                    format!("unterminated string at {}", s - 1),
                ));
            }
            out.push(Tok::Str(c[s..i].iter().collect()));
            i += 1;
        } else if ch == '/' && matches!(out.last(), Some(Tok::Op("~"))) {
            i += 1;
            let s = i;
            while i < c.len() && c[i] != '/' {
                if c[i] == '\\' {
                    i += 1;
                }
                i += 1;
            }
            if i >= c.len() {
                return Err(error(
                    ErrorKind::UnterminatedRegex,
                    s - 1,
                    c.len() - (s - 1),
                    format!("unterminated regex at {}", s - 1),
                ));
            }
            out.push(Tok::Re(c[s..i].iter().collect()));
            i += 1;
        } else if ch == '(' {
            out.push(Tok::LP);
            i += 1;
        } else if ch == ')' {
            out.push(Tok::RP);
            i += 1;
        } else if ch == ',' {
            out.push(Tok::Comma);
            i += 1;
        } else {
            let rest: String = c[i..].iter().take(2).collect();
            let op = OPS.iter().find(|o| rest.starts_with(**o)).ok_or_else(|| {
                error(
                    ErrorKind::UnexpectedChar,
                    i,
                    1,
                    format!("unexpected '{ch}' at {i}"),
                )
            })?;
            out.push(Tok::Op(if *op == "=" { "==" } else { op }));
            i += op.len();
        }
        spans.push((start, i - start));
    }
    Ok((out, spans))
}

#[derive(Debug, Clone)]
enum Expr {
    Num(f64),
    Str(String),
    Re(Regex),
    Field(&'static str),
    Un(&'static str, Box<Expr>),
    Bin(&'static str, Box<Expr>, Box<Expr>),
    /// aggregate id, function name, args
    Agg(usize, String, Vec<Expr>),
}

pub const FIELDS: [&str; 25] = [
    "name",
    "path",
    "extension",
    "ext",
    "language",
    "status",
    "binary",
    "generated",
    "additions",
    "deletions",
    "net",
    "ratio",
    "hunks",
    "size",
    "viewed",
    "comments",
    "unresolved",
    "ai",
    "noisy",
    "added",
    "removed",
    "changed",
    "whitespace",
    "meaningful",
    "content",
];
pub const FUNCS: [&str; 7] = ["avg", "sum", "max", "min", "count", "top", "bottom"];

struct Parser {
    t: Vec<Tok>,
    spans: Vec<Span>,
    /// length of the source in characters
    end: usize,
    p: usize,
    aggs: usize,
    depth: usize,
}
const MAX_DEPTH: usize = 64;

impl Parser {
    /// An error on token `i`, or just past the end of the source when there is no such token.
    fn at(&self, i: usize, kind: ErrorKind, message: impl Into<String>) -> ParseError {
        let (start, length) = self.spans.get(i).copied().unwrap_or((self.end, 1));
        error(kind, start, length, message)
    }
    fn peek_op(&self) -> Option<&'static str> {
        if let Some(Tok::Op(o)) = self.t.get(self.p) {
            Some(o)
        } else {
            None
        }
    }
    fn bin(&mut self, level: usize) -> Result<Expr, ParseError> {
        if level == 0 {
            self.depth += 1;
            if self.depth > MAX_DEPTH {
                return Err(self.at(self.p, ErrorKind::TooDeep, "expression nested too deeply"));
            }
        }
        let r = self.bin_inner(level);
        if level == 0 {
            self.depth -= 1;
        }
        r
    }
    fn bin_inner(&mut self, level: usize) -> Result<Expr, ParseError> {
        const LV: [&[&str]; 5] = [
            &["||"],
            &["&&"],
            &["==", "!=", "<", ">", "<=", ">=", "~"],
            &["+", "-"],
            &["*", "/", "%"],
        ];
        if level == LV.len() {
            return self.unary();
        }
        let mut l = self.bin(level + 1)?;
        while let Some(o) = self.peek_op() {
            if !LV[level].contains(&o) {
                break;
            }
            self.p += 1;
            let r = self.bin(level + 1)?;
            l = Expr::Bin(o, Box::new(l), Box::new(r));
        }
        Ok(l)
    }
    fn unary(&mut self) -> Result<Expr, ParseError> {
        match self.peek_op() {
            Some(o @ ("!" | "-")) => {
                self.p += 1;
                self.depth += 1;
                if self.depth > MAX_DEPTH {
                    return Err(self.at(
                        self.p,
                        ErrorKind::TooDeep,
                        "expression nested too deeply",
                    ));
                }
                let r = self.unary();
                self.depth -= 1;
                Ok(Expr::Un(o, Box::new(r?)))
            }
            _ => self.atom(),
        }
    }
    fn atom(&mut self) -> Result<Expr, ParseError> {
        let here = self.p;
        let tok = self.t.get(here).cloned().ok_or_else(|| {
            self.at(
                here,
                ErrorKind::UnexpectedEnd,
                "unexpected end of expression",
            )
        })?;
        self.p += 1;
        match tok {
            Tok::Num(n) => Ok(Expr::Num(n)),
            Tok::Str(s) => Ok(Expr::Str(s)),
            Tok::Re(r) => Regex::new(&r)
                .map(Expr::Re)
                .map_err(|e| self.at(here, ErrorKind::InvalidRegex, format!("invalid regex: {e}"))),
            Tok::LP => {
                let e = self.bin(0)?;
                self.expect_rp()?;
                Ok(e)
            }
            Tok::Id(id) => {
                if matches!(self.t.get(self.p), Some(Tok::LP)) {
                    if !FUNCS.contains(&id.as_str()) {
                        return Err(self.at(
                            here,
                            ErrorKind::UnknownFunction,
                            format!("unknown function '{id}' (try: {})", FUNCS.join(", ")),
                        ));
                    }
                    self.p += 1;
                    let mut args = Vec::new();
                    if !matches!(self.t.get(self.p), Some(Tok::RP)) {
                        loop {
                            args.push(self.bin(0)?);
                            if matches!(self.t.get(self.p), Some(Tok::Comma)) {
                                self.p += 1
                            } else {
                                break;
                            }
                        }
                    }
                    self.expect_rp()?;
                    let need = if id == "top" || id == "bottom" { 2 } else { 1 };
                    if args.len() != need {
                        let mut e = self.at(
                            here,
                            ErrorKind::ArgumentCount,
                            format!("{id}() takes {need} argument(s)"),
                        );
                        let (last, len) = self.spans[self.p - 1];
                        e.length = last + len + 1 - e.column;
                        return Err(e);
                    }
                    self.aggs += 1;
                    Ok(Expr::Agg(self.aggs - 1, id, args))
                } else {
                    match id.as_str() {
                        "true" => Ok(Expr::Num(1.0)),
                        "false" => Ok(Expr::Num(0.0)),
                        _ => FIELDS
                            .iter()
                            .find(|f| **f == id)
                            .map(|f| Expr::Field(f))
                            .ok_or_else(|| {
                                self.at(
                                    here,
                                    ErrorKind::UnknownField,
                                    format!("unknown field '{id}'"),
                                )
                            }),
                    }
                }
            }
            Tok::RP => Err(self.at(here, ErrorKind::UnexpectedToken, "unexpected ')'")),
            Tok::Comma => Err(self.at(here, ErrorKind::UnexpectedToken, "unexpected ','")),
            Tok::Op(o) => Err(self.at(
                here,
                ErrorKind::UnexpectedToken,
                format!("unexpected operator '{o}'"),
            )),
        }
    }
    fn expect_rp(&mut self) -> Result<(), ParseError> {
        if matches!(self.t.get(self.p), Some(Tok::RP)) {
            self.p += 1;
            Ok(())
        } else {
            Err(self.at(self.p, ErrorKind::ExpectedParen, "expected ')'"))
        }
    }
}

/// Language name of a file extension (empty when unknown): the value of the `language` field.
pub fn language(ext: &str) -> &'static str {
    match ext {
        "rs" => "rust",
        "py" => "python",
        "ts" | "tsx" => "typescript",
        "js" | "jsx" => "javascript",
        "c" | "h" => "c",
        "cc" | "cpp" | "hpp" => "cpp",
        "go" => "go",
        "java" => "java",
        "md" => "markdown",
        "toml" => "toml",
        "json" => "json",
        _ => "",
    }
}

fn field(name: &str, f: &FileStat) -> Val {
    match name {
        "name" => Val::Str(f.name().into()),
        "path" => Val::Str(f.path.clone()),
        "extension" | "ext" => Val::Str(f.ext().into()),
        "language" => Val::Str(language(f.ext()).into()),
        "status" => Val::Str(f.status.as_str().into()),
        "binary" => Val::Bool(f.binary),
        "generated" => Val::Bool(f.generated),
        "additions" | "added" => Val::Num(f.additions as f64),
        "deletions" | "removed" => Val::Num(f.deletions as f64),
        "net" => Val::Num(f.net() as f64),
        "ratio" => Val::Num(f.change_ratio()),
        "hunks" => Val::Num(f.hunks as f64),
        "size" => Val::Num(f.size as f64),
        "viewed" => Val::Bool(f.viewed),
        "comments" => Val::Num(f.comments as f64),
        "unresolved" => Val::Num(f.unresolved as f64),
        "ai" => Val::Bool(f.ai_flagged),
        "noisy" => Val::Bool(f.noisy()),
        "changed" => Val::Num(f.changed() as f64),
        "whitespace" => Val::Bool(f.ws_only()),
        "meaningful" => Val::Num(f.meaningful as f64),
        "content" => Val::Str(f.content.as_deref().unwrap_or("").into()),
        _ => Val::Bool(false),
    }
}

/// A compiled expression. Aggregates are computed in a second pass over the index.
#[derive(Debug, Clone)]
pub struct Compiled {
    expr: Expr,
    n_aggs: usize,
}

pub fn compile(src: &str) -> Result<Compiled, String> {
    parse(src).map_err(|e| e.message)
}

/// Like [`compile`], but the error says where it is and what would fit there.
pub fn parse(src: &str) -> Result<Compiled, ParseError> {
    parse_at(src).map_err(|mut e| {
        e.suggestions = suggestions_for(src, &e);
        e
    })
}

fn parse_at(src: &str) -> Result<Compiled, ParseError> {
    let (t, spans) = lex(src)?;
    if t.is_empty() {
        return Err(error(ErrorKind::Empty, 0, 1, "empty expression"));
    }
    let mut p = Parser {
        t,
        spans,
        end: src.chars().count(),
        p: 0,
        aggs: 0,
        depth: 0,
    };
    let expr = p.bin(0)?;
    if p.p < p.t.len() {
        return Err(p.at(
            p.p,
            ErrorKind::UnexpectedToken,
            format!("unexpected token at position {}", p.p),
        ));
    }
    Ok(Compiled {
        expr,
        n_aggs: p.aggs,
    })
}

/// Checks a filter the way [`filter`] reads it: an empty one is valid (it keeps every file).
pub fn check_filter(src: &str) -> Result<(), ParseError> {
    if src.trim().is_empty() {
        return Ok(());
    }
    parse(src).map(|_| ())
}

/// Checks a sort the way [`sort`] reads it; the column of an error counts from the start of the whole sort expression.
pub fn check_sort(src: &str) -> Result<(), ParseError> {
    if src.trim().is_empty() {
        return Ok(());
    }
    let mut offset = 0;
    for part in split_top(src) {
        let lead = part.chars().count() - part.trim_start().chars().count();
        parse(tier(&part).0).map_err(|mut e| {
            e.column += offset + lead;
            e
        })?;
        offset += part.chars().count() + 1;
    }
    Ok(())
}

/// One sort tier without its direction: ("additions", true) for " additions desc ".
fn tier(part: &str) -> (&str, bool) {
    let p = part.trim();
    if let Some(x) = p.strip_suffix(" desc") {
        (x, true)
    } else if let Some(x) = p.strip_suffix(" asc") {
        (x, false)
    } else {
        (p, false)
    }
}

/// Names that would fit where the error is: close field or function names, or what completes the text before it.
fn suggestions_for(src: &str, e: &ParseError) -> Vec<String> {
    let word: String = src
        .chars()
        .skip(e.column - 1)
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect::<String>()
        .to_lowercase();
    let close = |names: &[&str]| -> Vec<String> {
        let mut v: Vec<(usize, &str)> = names
            .iter()
            .filter_map(|n| {
                let d = edit_distance(&word, n);
                (d <= 2 && d < word.len() || word.len() >= 3 && n.contains(word.as_str()))
                    .then_some((d, *n))
            })
            .collect();
        v.sort();
        v.into_iter().take(5).map(|(_, n)| n.to_string()).collect()
    };
    match e.kind {
        ErrorKind::UnknownField => close(&FIELDS),
        ErrorKind::UnknownFunction => close(&FUNCS),
        ErrorKind::ExpectedParen => vec![")".into()],
        ErrorKind::UnexpectedEnd => complete_at(&format!(
            "{} ",
            src.chars().take(e.column - 1).collect::<String>()
        ))
        .0
        .into_iter()
        .take(8)
        .map(|s| s.insert)
        .collect(),
        _ => Vec::new(),
    }
}

fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let next = (prev + usize::from(x != *y))
                .min(row[j] + 1)
                .min(row[j + 1] + 1);
            prev = row[j + 1];
            row[j + 1] = next;
        }
    }
    row[b.len()]
}

enum AggVal {
    Scalar(f64),
    Threshold(f64, bool),
}

fn eval(e: &Expr, f: &FileStat, aggs: &[AggVal]) -> Val {
    match e {
        Expr::Num(n) => Val::Num(*n),
        Expr::Str(s) => Val::Str(s.clone()),
        Expr::Re(r) => Val::Str(r.as_str().into()),
        Expr::Field(n) => field(n, f),
        Expr::Un("!", x) => Val::Bool(!eval(x, f, aggs).truthy()),
        Expr::Un(_, x) => Val::Num(-eval(x, f, aggs).num()),
        Expr::Bin(op, a, b) => {
            if *op == "&&" {
                return Val::Bool(eval(a, f, aggs).truthy() && eval(b, f, aggs).truthy());
            }
            if *op == "||" {
                return Val::Bool(eval(a, f, aggs).truthy() || eval(b, f, aggs).truthy());
            }
            if *op == "~" {
                // `content` can be megabytes: search it in place instead of copying it into a value
                let owned;
                let l: &str = if matches!(&**a, Expr::Field("content")) {
                    f.content.as_deref().unwrap_or("")
                } else {
                    owned = eval(a, f, aggs).text();
                    &owned
                };
                return Val::Bool(match &**b {
                    Expr::Re(r) => r.is_match(l),
                    o => l.contains(&eval(o, f, aggs).text()),
                });
            }
            let (l, r) = (eval(a, f, aggs), eval(b, f, aggs));
            let both_num = matches!(
                (&l, &r),
                (Val::Num(_), Val::Num(_))
                    | (Val::Bool(_), Val::Num(_))
                    | (Val::Num(_), Val::Bool(_))
            );
            match *op {
                "+" => Val::Num(l.num() + r.num()),
                "-" => Val::Num(l.num() - r.num()),
                "*" => Val::Num(l.num() * r.num()),
                "/" => Val::Num(l.num() / r.num()),
                "%" => Val::Num(l.num() % r.num()),
                _ => {
                    let ord = if both_num {
                        l.num().partial_cmp(&r.num())
                    } else {
                        Some(l.text().cmp(&r.text()))
                    };
                    let o = ord.unwrap_or(Ordering::Less);
                    Val::Bool(match *op {
                        "==" => ord == Some(Ordering::Equal),
                        "!=" => ord != Some(Ordering::Equal),
                        "<" => o == Ordering::Less,
                        ">" => o == Ordering::Greater,
                        "<=" => o != Ordering::Greater,
                        _ => o != Ordering::Less,
                    })
                }
            }
        }
        Expr::Agg(id, name, args) => match &aggs[*id] {
            AggVal::Scalar(v) => Val::Num(*v),
            AggVal::Threshold(t, top) => {
                let _ = name;
                let v = eval(&args[1], f, aggs).num();
                Val::Bool(if *top { v >= *t } else { v <= *t })
            }
        },
    }
}

fn collect<'a>(e: &'a Expr, out: &mut Vec<&'a Expr>) {
    match e {
        Expr::Un(_, x) => collect(x, out),
        Expr::Bin(_, a, b) => {
            collect(a, out);
            collect(b, out)
        }
        Expr::Agg(_, _, args) => {
            for a in args {
                collect(a, out);
            }
            out.push(e)
        }
        _ => {}
    }
}

impl Compiled {
    fn prepare(&self, files: &[FileStat]) -> Vec<AggVal> {
        let mut nodes = Vec::new();
        collect(&self.expr, &mut nodes);
        nodes.sort_by_key(|n| if let Expr::Agg(i, ..) = n { *i } else { 0 });
        let mut vals: Vec<AggVal> = Vec::new();
        // inner aggregates have larger ids than outer ones do not occur in practice; compute in id order with progressive fill
        for _ in 0..self.n_aggs {
            vals.push(AggVal::Scalar(0.0));
        }
        for n in nodes {
            let Expr::Agg(id, name, args) = n else {
                continue;
            };
            let col_expr = args.last().unwrap();
            let col: Vec<f64> = files
                .iter()
                .map(|f| eval(col_expr, f, &vals).num())
                .collect();
            vals[*id] = match name.as_str() {
                "avg" => AggVal::Scalar(if col.is_empty() {
                    0.0
                } else {
                    col.iter().sum::<f64>() / col.len() as f64
                }),
                "sum" => AggVal::Scalar(col.iter().sum()),
                "max" => AggVal::Scalar(col.iter().cloned().fold(f64::MIN, f64::max)),
                "min" => AggVal::Scalar(col.iter().cloned().fold(f64::MAX, f64::min)),
                "count" => AggVal::Scalar(
                    files
                        .iter()
                        .filter(|f| eval(col_expr, f, &vals).truthy())
                        .count() as f64,
                ),
                _ => {
                    let k = files
                        .first()
                        .map_or(0.0, |f| eval(&args[0], f, &vals).num())
                        .max(0.0) as usize;
                    let mut s = col.clone();
                    let top = name == "top";
                    s.sort_by(|a, b| if top { b.total_cmp(a) } else { a.total_cmp(b) });
                    AggVal::Threshold(
                        if k == 0 || s.is_empty() {
                            if top {
                                f64::INFINITY
                            } else {
                                f64::NEG_INFINITY
                            }
                        } else {
                            s[(k - 1).min(s.len() - 1)]
                        },
                        top,
                    )
                }
            };
        }
        vals
    }
}

/// True when the expression reads file text (the `content` field), so the caller loads it before filtering or sorting.
pub fn uses_content(src: &str) -> bool {
    lex(src)
        .map(|(t, _)| t.iter().any(|t| matches!(t, Tok::Id(i) if i == "content")))
        .unwrap_or(false)
}

/// Returns indexes of files matching the filter, in original order.
pub fn filter(files: &[FileStat], src: &str) -> Result<Vec<usize>, String> {
    if src.trim().is_empty() {
        return Ok((0..files.len()).collect());
    }
    let c = compile(src)?;
    let aggs = c.prepare(files);
    Ok(files
        .iter()
        .enumerate()
        .filter(|(_, f)| eval(&c.expr, f, &aggs).truthy())
        .map(|(i, _)| i)
        .collect())
}

/// Multi-key sort: "additions + deletions desc, name asc". Stable. Sorts `idx` in place.
pub fn sort(files: &[FileStat], idx: &mut [usize], src: &str) -> Result<(), String> {
    if src.trim().is_empty() {
        return Ok(());
    }
    let mut keys = Vec::new();
    for part in split_top(src) {
        let (e, desc) = tier(&part);
        let c = compile(e)?;
        let a = c.prepare(files);
        keys.push((c, a, desc));
    }
    idx.sort_by(|&a, &b| {
        for (c, aggs, desc) in &keys {
            let (x, y) = (
                eval(&c.expr, &files[a], aggs),
                eval(&c.expr, &files[b], aggs),
            );
            let o = match (&x, &y) {
                (Val::Str(p), Val::Str(q)) => p.cmp(q),
                _ => x.num().partial_cmp(&y.num()).unwrap_or(Ordering::Equal),
            };
            let o = if *desc { o.reverse() } else { o };
            if o != Ordering::Equal {
                return o;
            }
        }
        Ordering::Equal
    });
    Ok(())
}

/// Splits a sort expression into tiers: ("additions + deletions", true) for "additions + deletions desc, name asc".
pub fn parse_tiers(src: &str) -> Vec<(String, bool)> {
    split_top(src)
        .into_iter()
        .filter_map(|p| {
            let p = p.trim();
            if p.is_empty() {
                return None;
            }
            Some(if let Some(x) = p.strip_suffix(" desc") {
                (x.trim().to_string(), true)
            } else if let Some(x) = p.strip_suffix(" asc") {
                (x.trim().to_string(), false)
            } else {
                (p.to_string(), false)
            })
        })
        .collect()
}
/// Inverse of [`parse_tiers`]; empty expressions are dropped.
pub fn format_tiers(t: &[(String, bool)]) -> String {
    t.iter()
        .filter(|(e, _)| !e.trim().is_empty())
        .map(|(e, d)| format!("{} {}", e.trim(), if *d { "desc" } else { "asc" }))
        .collect::<Vec<_>>()
        .join(", ")
}

fn split_top(s: &str) -> Vec<String> {
    let (mut d, mut cur, mut out) = (0, String::new(), Vec::new());
    for ch in s.chars() {
        match ch {
            '(' => d += 1,
            ')' => d -= 1,
            ',' if d == 0 => {
                out.push(std::mem::take(&mut cur));
                continue;
            }
            _ => {}
        }
        cur.push(ch);
    }
    out.push(cur);
    out
}

/// Autocomplete candidates for the token being typed at the end of `prefix`.
pub fn complete(prefix: &str) -> Vec<&'static str> {
    let word: String = prefix
        .chars()
        .rev()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    if word.is_empty() {
        return vec![];
    }
    FIELDS
        .iter()
        .chain(FUNCS.iter())
        .copied()
        .filter(|c| c.starts_with(&word) && *c != word)
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Suggestion {
    pub label: String,
    pub detail: &'static str,
    /// text that replaces the word being typed
    pub insert: String,
    pub kind: &'static str,
}

fn field_doc(f: &str) -> &'static str {
    match f {
        "name" => "file name",
        "path" => "full path",
        "extension" | "ext" => "extension without the dot",
        "language" => "detected language",
        "status" => "added, modified, deleted, renamed",
        "binary" => "binary file",
        "generated" => "generated or vendored file",
        "noisy" => "collapsed by default (lockfiles, generated, huge)",
        "additions" | "added" => "lines added",
        "deletions" | "removed" => "lines removed",
        "net" => "additions minus deletions",
        "changed" => "additions plus deletions",
        "ratio" => "balance of adds and removes, 0 to 0.5",
        "hunks" => "number of hunks",
        "size" => "file size in bytes",
        "viewed" => "marked as viewed",
        "comments" => "number of comments",
        "unresolved" => "unresolved threads",
        "ai" => "flagged by AI",
        "whitespace" => "only whitespace changed",
        "meaningful" => "lines changed ignoring whitespace",
        "content" => {
            "text of the added and removed lines: content ~ \"todo\" or content ~ /(?i)unwrap\\(/"
        }
        _ => "",
    }
}
/// The value type of a field: `number`, `string` or `boolean`.
pub fn field_type(f: &str) -> &'static str {
    match field(f, &FileStat::new("a", perusal_diff::Status::Added, 0, 0)) {
        Val::Num(_) => "number",
        Val::Str(_) => "string",
        Val::Bool(_) => "boolean",
    }
}

/// Every field as (name, type, description), in the order of [`FIELDS`].
pub fn field_table() -> Vec<(&'static str, &'static str, &'static str)> {
    FIELDS
        .iter()
        .map(|f| (*f, field_type(f), field_doc(f)))
        .collect()
}

/// Every aggregate function as (name, description), in the order of [`FUNCS`].
pub fn function_table() -> Vec<(&'static str, &'static str)> {
    FUNCS.iter().map(|f| (*f, func_doc(f))).collect()
}

/// The field table as Markdown (embedded in the CLI's filter guide).
pub fn field_table_markdown() -> String {
    let mut s = String::from("| Field | Type | Description |\n| --- | --- | --- |\n");
    for (n, t, d) in field_table() {
        s.push_str(&format!("| `{n}` | {t} | {} |\n", d.replace('|', "\\|")));
    }
    s
}

fn func_doc(f: &str) -> &'static str {
    match f {
        "avg" => "average over all files",
        "sum" => "total over all files",
        "max" => "largest value",
        "min" => "smallest value",
        "count" => "how many files match",
        "top" => "top(n, expr): the n largest",
        "bottom" => "bottom(n, expr): the n smallest",
        _ => "",
    }
}

/// Suggestions for the text before the caret, plus how many chars before the caret the chosen suggestion replaces.
pub fn suggest(before: &str) -> (Vec<Suggestion>, usize) {
    let word: String = before
        .chars()
        .rev()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let wl = word.chars().count();
    let lower = word.to_lowercase();
    // value suggestions after `field ==`
    let head = &before[..before.len() - word.len()];
    let h = head.trim_end().trim_end_matches('"').trim_end();
    for (field, values) in [
        ("status", &["added", "modified", "deleted", "renamed"][..]),
        (
            "language",
            &[
                "rust",
                "python",
                "typescript",
                "javascript",
                "c",
                "cpp",
                "go",
                "java",
                "markdown",
                "toml",
                "json",
            ][..],
        ),
    ] {
        for op in ["==", "!=", "="] {
            if h.ends_with(&format!("{field} {op}")) || h.ends_with(&format!("{field}{op}")) {
                let quoted = head.trim_end().ends_with('"');
                let out: Vec<Suggestion> = values
                    .iter()
                    .filter(|v| v.starts_with(&lower))
                    .map(|v| Suggestion {
                        label: v.to_string(),
                        detail: "value",
                        insert: if quoted {
                            v.to_string()
                        } else {
                            format!("\"{v}\"")
                        },
                        kind: "value",
                    })
                    .collect();
                return (out, wl);
            }
        }
    }
    if word.is_empty() {
        // at the start of an expression, offer the common fields
        if before.trim().is_empty() {
            return (
                [
                    "additions",
                    "name",
                    "path",
                    "status",
                    "viewed",
                    "noisy",
                    "deletions",
                    "language",
                ]
                .iter()
                .map(|f| Suggestion {
                    label: f.to_string(),
                    detail: field_doc(f),
                    insert: f.to_string(),
                    kind: "field",
                })
                .collect(),
                0,
            );
        }
        return (vec![], 0);
    }
    if word.chars().all(|c| c.is_ascii_digit()) {
        return (vec![], wl);
    }
    let mut out: Vec<Suggestion> = vec![];
    for f in FIELDS
        .iter()
        .filter(|f| f.starts_with(&lower) && **f != lower)
    {
        out.push(Suggestion {
            label: f.to_string(),
            detail: field_doc(f),
            insert: f.to_string(),
            kind: "field",
        });
    }
    for f in FUNCS
        .iter()
        .filter(|f| f.starts_with(&lower) && **f != lower)
    {
        out.push(Suggestion {
            label: format!("{f}()"),
            detail: func_doc(f),
            insert: format!("{f}("),
            kind: "function",
        });
    }
    if out.is_empty() {
        for f in FIELDS.iter().filter(|f| f.contains(&lower) && **f != lower) {
            out.push(Suggestion {
                label: f.to_string(),
                detail: field_doc(f),
                insert: f.to_string(),
                kind: "field",
            });
        }
    }
    out.truncate(8);
    (out, wl)
}

const OP_DOCS: [(&str, &str); 14] = [
    ("&&", "and"),
    ("||", "or"),
    ("==", "equal"),
    ("!=", "not equal"),
    ("<", "less than"),
    ("<=", "at most"),
    (">", "greater than"),
    (">=", "at least"),
    ("~", "matches /regex/ or \"substring\""),
    ("+", "add"),
    ("-", "subtract"),
    ("*", "multiply"),
    ("/", "divide"),
    ("%", "remainder"),
];

/// [`suggest`] plus operators: after a finished term it offers the operators (also completing a half typed one), and after an
/// operator, `(` or `,` it offers fields and functions. Returns the suggestions and how many characters before the caret they replace.
pub fn complete_at(before: &str) -> (Vec<Suggestion>, usize) {
    let (s, n) = suggest(before);
    if !s.is_empty() {
        return (s, n);
    }
    let op = |(o, d): &(&'static str, &'static str)| Suggestion {
        label: o.to_string(),
        detail: d,
        insert: o.to_string(),
        kind: "operator",
    };
    let symbols: String = before
        .chars()
        .rev()
        .take_while(|c| "&|=<>".contains(*c))
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    if !symbols.is_empty() {
        let longer: Vec<Suggestion> = OP_DOCS
            .iter()
            .filter(|(o, _)| o.starts_with(&symbols) && *o != symbols)
            .map(op)
            .collect();
        if !longer.is_empty() {
            return (longer, symbols.len());
        }
    }
    let t = before.trim_end();
    let Ok((tokens, _)) = lex(t) else {
        return (Vec::new(), 0);
    };
    match tokens.last() {
        None | Some(Tok::Op(_) | Tok::LP | Tok::Comma) => {
            let fields = FIELDS.iter().map(|f| Suggestion {
                label: f.to_string(),
                detail: field_doc(f),
                insert: f.to_string(),
                kind: "field",
            });
            let funcs = FUNCS.iter().map(|f| Suggestion {
                label: format!("{f}()"),
                detail: func_doc(f),
                insert: format!("{f}("),
                kind: "function",
            });
            (fields.chain(funcs).collect(), 0)
        }
        // a term is finished: a field, literal or `)` followed by a space (or a `)` / literal that cannot grow)
        Some(last)
            if before.ends_with(char::is_whitespace)
                || matches!(last, Tok::RP | Tok::Str(_) | Tok::Re(_)) =>
        {
            if matches!(last, Tok::Id(i) if FUNCS.contains(&i.as_str())) {
                return (Vec::new(), 0);
            }
            (OP_DOCS.iter().map(op).collect(), 0)
        }
        _ => (Vec::new(), 0),
    }
}

/// Suggestions for the sort field: expressions as in the filter, then `asc`/`desc` after a finished term.
pub fn suggest_sort(before: &str) -> (Vec<Suggestion>, usize) {
    let word: String = before
        .chars()
        .rev()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let wl = word.chars().count();
    let dir = |l: &str, d: &'static str| Suggestion {
        label: l.into(),
        detail: d,
        insert: l.into(),
        kind: "order",
    };
    let trimmed = before.trim_end();
    let after_term = before.ends_with(' ')
        && !trimmed.is_empty()
        && !trimmed.ends_with([
            ',', '+', '-', '*', '/', '%', '(', '&', '|', '<', '>', '=', '!', '~',
        ]);
    if after_term {
        return (
            vec![dir("desc", "largest first"), dir("asc", "smallest first")],
            0,
        );
    }
    let (mut s, n) = suggest(before);
    for (l, d) in [("asc", "smallest first"), ("desc", "largest first")] {
        if !word.is_empty() && l.starts_with(&word.to_lowercase()) && l != word {
            s.insert(0, dir(l, d));
        }
    }
    if before.trim().is_empty() {
        s = vec![
            Suggestion {
                label: "additions + deletions".into(),
                detail: "total changed lines",
                insert: "additions + deletions desc".into(),
                kind: "example",
            },
            Suggestion {
                label: "name".into(),
                detail: "alphabetical",
                insert: "name asc".into(),
                kind: "example",
            },
            Suggestion {
                label: "path".into(),
                detail: "by path",
                insert: "path asc".into(),
                kind: "example",
            },
        ];
        return (s, 0);
    }
    let n = n.max(if s.first().map(|x| x.kind == "order").unwrap_or(false) {
        wl
    } else {
        0
    });
    (s, n)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sort_suggestions() {
        let (s, _) = suggest_sort("additions + deletions ");
        assert_eq!(s[0].insert, "desc");
        let (s, n) = suggest_sort("name a");
        assert!(s.iter().any(|x| x.insert == "asc") && n == 1);
        assert!(suggest_sort("").0.iter().any(|x| x.insert.contains("desc")));
        assert!(
            suggest_sort("additions, ").0.is_empty()
                || suggest_sort("additions, ").0[0].kind != "order"
        );
    }
    #[test]
    fn suggestions() {
        let (s, n) = suggest("name ~ /x/ && add");
        assert_eq!(n, 3);
        assert!(s
            .iter()
            .any(|x| x.insert == "additions" && x.kind == "field"));
        let (s, _) = suggest("av");
        assert_eq!(s[0].insert, "avg(");
        let (s, n) = suggest("status == \"ad");
        assert_eq!((s[0].insert.as_str(), n), ("added", 2));
        let (s, _) = suggest("status == ");
        assert!(s.iter().any(|x| x.insert == "\"deleted\""));
        assert!(!suggest("").0.is_empty());
        assert!(suggest("additions > ").0.is_empty());
        assert!(suggest("additions > 5").0.is_empty());
        assert!(suggest("zzz").0.is_empty());
        let (s, _) = suggest("tions");
        assert!(s.iter().any(|x| x.label == "additions"));
    }

    use perusal_diff::Status;
    fn files() -> Vec<FileStat> {
        let mut v = vec![
            FileStat::new("src/a.rs", Status::Modified, 100, 10),
            FileStat::new("tests/a_test.rs", Status::Added, 5, 0),
            FileStat::new("src/b.py", Status::Modified, 1, 1),
            FileStat::new("Cargo.lock", Status::Modified, 900, 800),
        ];
        v[1].viewed = true;
        v
    }
    #[test]
    fn basic() {
        assert_eq!(filter(&files(), "additions > 50").unwrap(), vec![0, 3]);
    }
    #[test]
    fn regex_and_not() {
        assert_eq!(
            filter(&files(), "name ~ /test/ && !viewed").unwrap(),
            Vec::<usize>::new()
        );
        assert_eq!(
            filter(&files(), "path ~ /^src/ && !viewed").unwrap(),
            vec![0, 2]
        );
    }
    #[test]
    fn strings() {
        assert_eq!(filter(&files(), "status == \"added\"").unwrap(), vec![1]);
        assert_eq!(filter(&files(), "ext = \"py\"").unwrap(), vec![2]);
    }
    #[test]
    fn aggregates() {
        assert_eq!(
            filter(&files(), "additions > avg(additions)").unwrap(),
            vec![3]
        );
        assert_eq!(
            filter(&files(), "top(2, additions + deletions)").unwrap(),
            vec![0, 3]
        );
        assert_eq!(filter(&files(), "bottom(1, additions)").unwrap(), vec![2]);
    }
    #[test]
    fn noisy_target() {
        assert_eq!(filter(&files(), "noisy").unwrap(), vec![3]);
    }
    #[test]
    fn tiers_roundtrip() {
        let t = parse_tiers("top(2, additions) desc, name");
        assert_eq!(
            t,
            vec![
                ("top(2, additions)".to_string(), true),
                ("name".to_string(), false)
            ]
        );
        assert_eq!(format_tiers(&t), "top(2, additions) desc, name asc");
        assert!(parse_tiers("").is_empty());
    }
    #[test]
    fn whitespace_fields() {
        let mut f = files();
        f[0].meaningful = 0;
        assert_eq!(filter(&f, "whitespace").unwrap(), vec![0]);
        assert_eq!(filter(&f, "meaningful == 0").unwrap(), vec![0]);
    }
    #[test]
    fn reference_lists_everything() {
        let r = reference();
        assert!(
            FIELDS.iter().all(|f| r.contains(f))
                && FUNCS.iter().all(|f| r.contains(f))
                && r.contains("whitespace")
        );
    }
    #[test]
    fn content_search() {
        let mut f = files();
        f[1].content = Some("let x = unwrap();\nTODO fix\n".into());
        f[2].content = Some("nothing".into());
        assert_eq!(filter(&f, "content ~ \"TODO\"").unwrap(), vec![1]);
        assert_eq!(filter(&f, "content ~ /(?i)todo|NOTH/").unwrap(), vec![1, 2]);
        assert_eq!(
            filter(
                &f,
                "content ~ \"x\" && additions > 0 && !(content ~ \"zzz\")"
            )
            .unwrap(),
            vec![1]
        );
        assert!(uses_content("a && content ~ \"x\""));
        assert!(!uses_content("name ~ \"content\""));
    }
    #[test]
    fn sorting() {
        let f = files();
        let mut i: Vec<usize> = (0..4).collect();
        sort(&f, &mut i, "additions + deletions desc, name asc").unwrap();
        assert_eq!(i, vec![3, 0, 1, 2]);
    }
    #[test]
    fn errors() {
        assert!(filter(&files(), "bogus > 1")
            .unwrap_err()
            .contains("unknown field"));
        assert!(filter(&files(), "(additions").is_err());
        assert!(filter(&files(), "name ~ /[/").is_err());
        assert!(filter(&files(), "foo(1)")
            .unwrap_err()
            .contains("unknown function"));
    }
    #[test]
    fn error_positions() {
        let at = |s: &str| {
            let e = parse(s).unwrap_err();
            (e.kind.code(), e.column, e.length)
        };
        assert_eq!(at("bogus >"), ("unknown_field", 1, 5));
        assert_eq!(at("additions >"), ("unexpected_end", 12, 1));
        assert_eq!(at("viewed && nmae ~ /x/"), ("unknown_field", 11, 4));
        assert_eq!(at("foo(1)"), ("unknown_function", 1, 3));
        assert_eq!(at("1 + avg(1, 2) > 0"), ("argument_count", 5, 9));
        assert_eq!(at("name ~ /[/"), ("invalid_regex", 8, 3));
        assert_eq!(at("name == \"abc"), ("unterminated_string", 9, 4));
        assert_eq!(at("name ~ /abc"), ("unterminated_regex", 8, 4));
        assert_eq!(at("1.2.3 > 0"), ("bad_number", 1, 5));
        assert_eq!(
            at("é > @"),
            ("unexpected_character", 5, 1),
            "columns count characters, not bytes"
        );
        assert_eq!(at("(additions"), ("expected_paren", 11, 1));
        assert_eq!(at("viewed viewed"), ("unexpected_token", 8, 6));
        assert_eq!(at("viewed && )"), ("unexpected_token", 11, 1));
        assert_eq!(at(""), ("empty_expression", 1, 1));
        assert_eq!(at(&"(".repeat(70)).0, "too_deep");
    }
    #[test]
    fn error_text_is_unchanged() {
        for (s, m) in [
            ("bogus > 1", "unknown field 'bogus'"),
            ("viewed viewed", "unexpected token at position 1"),
            ("name == \"a", "unterminated string at 8"),
            ("", "empty expression"),
        ] {
            assert_eq!(compile(s).unwrap_err(), m, "{s}");
        }
    }
    #[test]
    fn error_suggestions() {
        assert_eq!(
            parse("additons > 1").unwrap_err().suggestions[0],
            "additions"
        );
        assert_eq!(parse("tpo(1, 2)").unwrap_err().suggestions[0], "top");
        assert!(parse("bogus > 1").unwrap_err().suggestions.is_empty());
        assert!(parse("additions >")
            .unwrap_err()
            .suggestions
            .contains(&"name".to_string()));
    }
    #[test]
    fn sort_errors_count_from_the_start_of_the_sort() {
        let e = check_sort("name asc,  bogus desc").unwrap_err();
        assert_eq!(
            (e.column, e.length, e.message.as_str()),
            (12, 5, "unknown field 'bogus'")
        );
        assert_eq!(check_sort("name,").unwrap_err().column, 6);
        assert!(
            check_sort("top(2, additions) desc, name").is_ok()
                && check_sort("").is_ok()
                && check_filter(" ").is_ok()
        );
    }
    #[test]
    fn aggregates_over_no_files_or_nan_do_not_panic() {
        let mut none: Vec<usize> = vec![];
        assert!(sort(&[], &mut none, "top(2, additions) desc").is_ok());
        assert!(filter(&[], "bottom(1, additions)").unwrap().is_empty());
        assert!(filter(
            &files(),
            "top(2, (additions - additions) / (deletions - deletions))"
        )
        .is_ok());
    }
    #[test]
    fn field_types() {
        assert_eq!(
            (
                field_type("additions"),
                field_type("path"),
                field_type("viewed"),
                field_type("content")
            ),
            ("number", "string", "boolean", "string")
        );
        assert_eq!(field_table().len(), FIELDS.len());
        assert!(
            field_table().iter().all(|r| !r.2.is_empty())
                && function_table().iter().all(|r| !r.1.is_empty())
        );
    }
    #[test]
    fn completes_operators() {
        let ops = |s: &str| {
            complete_at(s)
                .0
                .into_iter()
                .map(|x| x.insert)
                .collect::<Vec<_>>()
        };
        assert!(ops("additions ").contains(&">=".to_string()));
        assert_eq!(ops("additions >"), vec![">="]);
        assert_eq!(ops("viewed &"), vec!["&&"]);
        assert!(ops("viewed && ").contains(&"noisy".to_string()));
        assert!(ops("(").contains(&"avg(".to_string()));
        assert!(ops("name ~ /x/").contains(&"&&".to_string()));
        assert!(ops("additions > 5").is_empty());
        assert_eq!(ops("add"), vec!["additions", "added"]);
    }
    #[test]
    fn autocomplete() {
        assert!(complete("x && add").contains(&"additions"));
    }
    #[test]
    fn never_panics_on_garbage() {
        for s in [
            "", "&&", "))((", "\"", "/", "~", "1 +", "top(", "top(1)", "a b c", "@@", "avg()",
            "!!!!",
        ] {
            let _ = filter(&files(), s);
        }
    }
}

#[cfg(test)]
/// Seeded pseudo-random inputs (not coverage guided); the coverage-guided target lives in /fuzz.
mod fuzz {
    use super::*;
    use perusal_diff::Status;
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn pick<'a>(&mut self, v: &[&'a str]) -> &'a str {
            v[(self.next() % v.len() as u64) as usize]
        }
    }
    const PIECES: [&str; 40] = [
        "additions",
        "name",
        "path",
        "viewed",
        "noisy",
        "top(",
        "avg(",
        "count(",
        ")",
        "(",
        ",",
        "&&",
        "||",
        "!",
        "~",
        "/x+/",
        "/",
        "\"",
        "\"a\"",
        "1",
        "2.5",
        ".",
        "+",
        "-",
        "*",
        "%",
        ">",
        "<=",
        "==",
        "=",
        " ",
        "\u{0}",
        "é",
        "😀",
        "\\",
        "[",
        "]",
        "{",
        "bottom(",
        "status",
    ];
    #[test]
    fn random_inputs_never_panic_or_hang() {
        let files = vec![
            FileStat::new("a.rs", Status::Added, 3, 1),
            FileStat::new("b/c.py", Status::Modified, 0, 9),
        ];
        let mut r = Rng(0x9E3779B97F4A7C15);
        for _ in 0..30_000 {
            let n = (r.next() % 12) as usize;
            let s: String = (0..n).map(|_| r.pick(&PIECES)).collect();
            let _ = filter(&files, &s);
            let mut idx = vec![0, 1];
            let _ = sort(&files, &mut idx, &s);
            let _ = complete(&s);
        }
        // mutations of valid expressions
        let valid = [
            "additions > avg(additions) && name ~ /test/ && !viewed",
            "top(10, additions + deletions)",
            "status == \"added\" || noisy",
        ];
        for v in valid {
            for i in 0..v.len() {
                if !v.is_char_boundary(i) {
                    continue;
                }
                let mut m = v.to_string();
                m.truncate(i);
                let _ = filter(&files, &m);
                let mut m2 = v.to_string();
                m2.insert_str(i, r.pick(&PIECES));
                let _ = filter(&files, &m2);
            }
        }
    }
    #[test]
    fn deep_nesting_is_rejected_not_overflowed() {
        let deep = format!("{}1{}", "(".repeat(100_000), ")".repeat(100_000));
        assert!(filter(&files_one(), &deep)
            .unwrap_err()
            .contains("too deeply"));
        assert!(filter(&files_one(), &"!".repeat(100_000)).is_err());
        assert!(filter(&files_one(), &format!("{}1", "-".repeat(100_000))).is_err());
    }
    fn files_one() -> Vec<FileStat> {
        vec![FileStat::new("a", Status::Added, 1, 1)]
    }
}

#[cfg(test)]
mod perf {
    use super::*;
    use perusal_diff::Status;
    /// Budget from the spec: filter/sort over a 10,000-file index in under 100 ms (release build).
    #[test]
    fn filter_and_sort_10k_files() {
        let files: Vec<FileStat> = (0..10_000)
            .map(|i| {
                FileStat::new(
                    &format!("src/m{}/f{i}.rs", i % 100),
                    Status::Modified,
                    (i % 97) as u32,
                    (i % 31) as u32,
                )
            })
            .collect();
        let t = std::time::Instant::now();
        let mut idx = filter(
            &files,
            "additions > avg(additions) && path ~ /m4/ || top(50, additions + deletions)",
        )
        .unwrap();
        sort(&files, &mut idx, "additions + deletions desc, name asc").unwrap();
        let ms = t.elapsed().as_millis();
        eprintln!("10k filter+sort: {ms} ms");
        assert!(
            ms < if cfg!(debug_assertions) { 2000 } else { 100 },
            "{ms} ms"
        );
    }
}

/// Plain-text documentation of the expression language, generated from the field and function tables (used in AI prompts).
pub fn reference() -> String {
    let mut s = String::from("Fields:\n");
    for f in FIELDS {
        s.push_str(&format!("- {f}: {}\n", field_doc(f)));
    }
    s.push_str("Functions (aggregates over all files):\n");
    for f in FUNCS {
        s.push_str(&format!("- {f}: {}\n", func_doc(f)));
    }
    s.push_str("Operators: && || ! == != < > <= >= + - * / % and `x ~ /regex/` (or `x ~ \"substring\"`). Booleans such as viewed or noisy can be used directly. `content` holds the text of the added and removed lines, so `content ~ \"TODO\"` or `content ~ /(?i)unwrap\\(/` finds files by what changed inside them. Examples: `additions > 50 && !viewed`, `name ~ /test/`, `changed > avg(changed)`, `top(5, changed)`.\n");
    s.push_str("Sorting: comma separated tiers, each an expression followed by asc or desc (default asc), e.g. `changed desc, path asc`.\n");
    s
}
