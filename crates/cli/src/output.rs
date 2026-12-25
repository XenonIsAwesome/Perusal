//! The one output layer every command prints through.
//!
//! A command never calls `println!`. It hands the layer rows ([`Output::rows`]), one document ([`Output::doc`]) or streamed events
//! ([`Output::event`]) and the layer renders them as a human table, one JSON envelope (`--json`) or JSON lines (`--jsonl`).
//! `--fields`, `--limit`, `--offset` and `--count` are implemented here once. Progress, hints, warnings and prompts go to stderr, so
//! stdout stays clean when piped. Colour and the pager only ever apply to human output on a terminal.
use crate::error::{CliError, CliResult};
use serde_json::{json, Map, Value};
use std::io::Write;

/// One row of a list: column key -> value. Insertion order is column order (serde_json `preserve_order`).
pub type Row = Map<String, Value>;

/// Version of the JSON envelope. Only additive changes happen within one schema number.
pub const SCHEMA: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Human,
    Json,
    Jsonl,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paint {
    Plain,
    Bold,
    Dim,
    Red,
    Green,
    Yellow,
    Blue,
    Magenta,
}

/// ANSI styling that switches itself off: with `on == false` every method returns the text untouched.
#[derive(Debug, Clone, Copy)]
pub struct Style {
    pub on: bool,
}

impl Style {
    pub fn paint(&self, p: Paint, s: &str) -> String {
        let code = match p {
            Paint::Plain => return s.to_string(),
            Paint::Bold => "1",
            Paint::Dim => "2",
            Paint::Red => "31",
            Paint::Green => "32",
            Paint::Yellow => "33",
            Paint::Blue => "34",
            Paint::Magenta => "35",
        };
        if self.on {
            format!("\x1b[{code}m{s}\x1b[0m")
        } else {
            s.to_string()
        }
    }
    pub fn bold(&self, s: &str) -> String {
        self.paint(Paint::Bold, s)
    }
    pub fn dim(&self, s: &str) -> String {
        self.paint(Paint::Dim, s)
    }
    pub fn red(&self, s: &str) -> String {
        self.paint(Paint::Red, s)
    }
    pub fn green(&self, s: &str) -> String {
        self.paint(Paint::Green, s)
    }
    pub fn yellow(&self, s: &str) -> String {
        self.paint(Paint::Yellow, s)
    }
}

/// A table column: the row key it shows, its header, alignment and an optional colouring rule (applied after padding).
#[derive(Clone)]
pub struct Col {
    pub key: &'static str,
    pub header: &'static str,
    pub right: bool,
    pub paint: Option<fn(&str) -> Paint>,
}

impl Col {
    pub fn new(key: &'static str, header: &'static str) -> Self {
        Col {
            key,
            header,
            right: false,
            paint: None,
        }
    }
    pub fn right(mut self) -> Self {
        self.right = true;
        self
    }
    pub fn paint(mut self, f: fn(&str) -> Paint) -> Self {
        self.paint = Some(f);
        self
    }
}

/// The global list/format options (`--json`, `--fields`, ...), already parsed.
#[derive(Debug, Clone)]
pub struct Options {
    pub format: Format,
    pub fields: Option<Vec<String>>,
    pub limit: Option<usize>,
    pub offset: usize,
    pub count: bool,
    pub quiet: bool,
    pub verbose: bool,
    /// Colour on stdout / on stderr.
    pub color: bool,
    pub err_color: bool,
    /// Pipe long human output through `$PAGER`. The caller sets this only when stdout is a terminal and `--no-pager` is absent.
    pub pager: bool,
    /// Pretty-print JSON (terminal) instead of compact (piped).
    pub pretty: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            format: Format::Human,
            fields: None,
            limit: None,
            offset: 0,
            count: false,
            quiet: false,
            verbose: false,
            color: false,
            err_color: false,
            pager: false,
            pretty: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ReviewRef {
    pub id: i64,
    pub target: String,
    pub head: String,
}

enum Body {
    Rows { cols: Vec<Col>, rows: Vec<Row> },
    Doc { value: Value, human: String },
}

pub struct Output {
    pub opts: Options,
    command: String,
    review: Option<ReviewRef>,
    warnings: Vec<(String, String)>,
    hints: Vec<String>,
    body: Option<Body>,
    events: Vec<Value>,
    out: Box<dyn Write>,
    err: Box<dyn Write>,
    finished: bool,
}

/// Lines above which a terminal gets the pager (`$LINES` when set, else 50).
fn page_threshold() -> usize {
    std::env::var("LINES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(50)
}

impl Output {
    pub fn new(opts: Options, command: &str, out: Box<dyn Write>, err: Box<dyn Write>) -> Self {
        Output {
            opts,
            command: command.into(),
            review: None,
            warnings: vec![],
            hints: vec![],
            body: None,
            events: vec![],
            out,
            err,
            finished: false,
        }
    }

    pub fn set_command(&mut self, name: &str) {
        self.command = name.into();
    }
    pub fn style(&self) -> Style {
        Style {
            on: self.opts.color,
        }
    }
    pub fn err_style(&self) -> Style {
        Style {
            on: self.opts.err_color,
        }
    }
    pub fn is_json(&self) -> bool {
        self.opts.format != Format::Human
    }

    // ---- what commands call ----

    /// The review this command worked on (the envelope's `review` object).
    pub fn set_review(&mut self, id: i64, target: &str, head: &str) {
        self.review = Some(ReviewRef {
            id,
            target: target.into(),
            head: head.into(),
        });
    }
    pub fn warn(&mut self, code: &str, message: &str) {
        let w = (code.to_string(), message.to_string());
        if !self.warnings.contains(&w) {
            self.warnings.push(w);
        }
    }
    /// A command worth running next (`hints` in JSON, `next:` on stderr).
    pub fn hint(&mut self, cmd: &str) {
        self.hints.push(cmd.into());
    }

    /// A list. `--fields`, `--offset`, `--limit` and `--count` are applied here; `rows` is the complete result.
    pub fn rows(&mut self, cols: Vec<Col>, rows: Vec<Row>) {
        self.body = Some(Body::Rows { cols, rows });
    }

    /// One document: `value` for JSON, `human` for a terminal (an empty string prints nothing).
    pub fn doc(&mut self, value: Value, human: impl Into<String>) {
        self.body = Some(Body::Doc {
            value,
            human: human.into(),
        });
    }

    /// One streamed event (`watch`, `ai --stream`). `--jsonl` prints it at once; human mode prints `human`; `--json` collects the events into `data`.
    pub fn event(&mut self, value: Value, human: &str) -> CliResult {
        match self.opts.format {
            Format::Jsonl => {
                let l = serde_json::to_string(&value)?;
                writeln!(self.out, "{l}")?;
                self.out.flush()?;
            }
            Format::Human => {
                writeln!(self.out, "{human}")?;
                self.out.flush()?;
            }
            Format::Json => self.events.push(value),
        }
        Ok(())
    }

    /// A progress line for stderr (never stdout), unless `--quiet`.
    pub fn progress(&mut self, msg: &str) {
        if self.opts.quiet {
            return;
        }
        let m = self.err_style().dim(msg);
        let _ = writeln!(self.err, "{m}");
    }

    /// Extra detail for `-v/--verbose` (which target won, which files and hosts were used), on stderr.
    pub fn verbose(&mut self, msg: &str) {
        if !self.opts.verbose {
            return;
        }
        let m = self.err_style().dim(msg);
        let _ = writeln!(self.err, "{m}");
    }

    /// For prompts: the stderr stream.
    pub fn stderr(&mut self) -> &mut dyn Write {
        &mut *self.err
    }

    // ---- rendering ----

    /// Renders what the command produced. Call exactly once, after a successful `run`.
    pub fn finish(&mut self) -> CliResult {
        if self.finished {
            return Ok(());
        }
        self.finished = true;
        let body = self.body.take();
        match self.opts.format {
            Format::Human => self.finish_human(body)?,
            Format::Json => {
                let (data, page) = self.json_data(body)?;
                let env = self.envelope(true, data, page, None);
                self.write_json(&env)?;
                self.stderr_notes();
            }
            Format::Jsonl => {
                let (data, _) = self.json_data(body)?;
                match data {
                    Some(Value::Array(items)) => {
                        for it in items {
                            writeln!(self.out, "{}", serde_json::to_string(&it)?)?;
                        }
                    }
                    Some(Value::Null) | None => {}
                    Some(v) => writeln!(self.out, "{}", serde_json::to_string(&v)?)?,
                }
                self.stderr_notes();
            }
        }
        self.out.flush()?;
        self.err.flush()?;
        Ok(())
    }

    /// Reports a failure: a JSON envelope on stdout for `--json`/`--jsonl`, `error[code] message` and `next:` on stderr otherwise.
    pub fn fail(&mut self, e: &CliError) {
        self.finished = true;
        match self.opts.format {
            Format::Human => {
                let s = self.err_style();
                let head = s.red(&format!("error[{}]", e.code.as_str()));
                let _ = writeln!(self.err, "{head} {}", e.message);
                if let Some(h) = &e.hint {
                    let mut lines = h.lines();
                    if let Some(first) = lines.next() {
                        let _ = writeln!(self.err, "  {} {first}", s.dim("next:"));
                    }
                    for l in lines {
                        let _ = writeln!(self.err, "  {l}");
                    }
                }
            }
            Format::Json | Format::Jsonl => {
                let env = self.envelope(false, None, None, Some(e));
                let _ = self.write_json(&env);
                self.stderr_notes_warnings_only();
            }
        }
        let _ = self.out.flush();
        let _ = self.err.flush();
    }

    fn write_json(&mut self, v: &Value) -> CliResult {
        let t = if self.opts.pretty && self.opts.format == Format::Json {
            serde_json::to_string_pretty(v)?
        } else {
            serde_json::to_string(v)?
        };
        writeln!(self.out, "{t}")?;
        Ok(())
    }

    fn envelope(
        &self,
        ok: bool,
        data: Option<Value>,
        page: Option<Value>,
        error: Option<&CliError>,
    ) -> Value {
        let mut m = Map::new();
        m.insert("schema".into(), json!(SCHEMA));
        m.insert("ok".into(), json!(ok));
        m.insert("command".into(), json!(self.command));
        if let Some(r) = &self.review {
            m.insert(
                "review".into(),
                json!({"id": r.id, "target": r.target, "head": r.head}),
            );
        }
        if let Some(d) = data {
            m.insert("data".into(), d);
        }
        if let Some(p) = page {
            m.insert("page".into(), p);
        }
        m.insert(
            "warnings".into(),
            Value::Array(
                self.warnings
                    .iter()
                    .map(|(c, msg)| json!({"code": c, "message": msg}))
                    .collect(),
            ),
        );
        m.insert("hints".into(), json!(self.hints));
        if let Some(e) = error {
            let mut em = Map::new();
            em.insert("code".into(), json!(e.code.as_str()));
            em.insert("exit".into(), json!(e.exit()));
            em.insert("message".into(), json!(e.message));
            em.insert("hint".into(), json!(e.hint));
            if let Some(s) = e.retry_after {
                em.insert("retry_after".into(), json!(s));
            }
            em.insert("retryable".into(), json!(e.retryable()));
            if let Some(i) = &e.item {
                em.insert("item".into(), (**i).clone());
            }
            m.insert("error".into(), Value::Object(em));
        }
        Value::Object(m)
    }

    /// `data` and `page` for the JSON forms.
    fn json_data(&mut self, body: Option<Body>) -> CliResult<(Option<Value>, Option<Value>)> {
        match body {
            Some(Body::Rows { rows, .. }) => {
                let total = rows.len();
                if self.opts.count {
                    return Ok((Some(json!({"count": total})), None));
                }
                let (rows, page) = self.page_rows(rows, total);
                let rows = self.select_fields(rows)?;
                Ok((
                    Some(Value::Array(rows.into_iter().map(Value::Object).collect())),
                    Some(page),
                ))
            }
            Some(Body::Doc { value, .. }) => Ok((Some(self.select_doc_fields(value)?), None)),
            None if !self.events.is_empty() => {
                Ok((Some(Value::Array(std::mem::take(&mut self.events))), None))
            }
            None => Ok((None, None)),
        }
    }

    fn page_rows(&self, rows: Vec<Row>, total: usize) -> (Vec<Row>, Value) {
        let offset = self.opts.offset.min(total);
        let end = self.opts.limit.map_or(total, |l| (offset + l).min(total));
        let next = (end < total).then_some(end);
        let shown: Vec<Row> = rows.into_iter().skip(offset).take(end - offset).collect();
        (
            shown,
            json!({"total": total, "offset": offset, "limit": self.opts.limit, "next_offset": next}),
        )
    }

    fn select_fields(&self, rows: Vec<Row>) -> CliResult<Vec<Row>> {
        let Some(fields) = &self.opts.fields else {
            return Ok(rows);
        };
        if let Some(first) = rows.first() {
            check_fields(fields, first.keys().map(String::as_str))?;
        }
        Ok(rows
            .into_iter()
            .map(|r| {
                fields
                    .iter()
                    .filter_map(|f| r.get(f).map(|v| (f.clone(), v.clone())))
                    .collect()
            })
            .collect())
    }

    fn select_doc_fields(&self, v: Value) -> CliResult<Value> {
        let (Some(fields), Value::Object(o)) = (&self.opts.fields, &v) else {
            return Ok(v);
        };
        check_fields(fields, o.keys().map(String::as_str))?;
        Ok(Value::Object(
            fields
                .iter()
                .filter_map(|f| o.get(f).map(|x| (f.clone(), x.clone())))
                .collect(),
        ))
    }

    fn finish_human(&mut self, body: Option<Body>) -> CliResult {
        let mut text = String::new();
        let mut footer = String::new();
        match body {
            Some(Body::Rows { cols, rows }) => {
                let total = rows.len();
                if self.opts.count {
                    text = format!("{total}\n");
                } else {
                    let (rows, page) = self.page_rows(rows, total);
                    let cols = self.pick_columns(cols, &rows)?;
                    if rows.is_empty() {
                        if !self.opts.quiet {
                            let m = self.err_style().dim("no results");
                            writeln!(self.err, "{m}")?;
                        }
                    } else {
                        text = render_table(&cols, &rows, self.style());
                    }
                    if let (false, Some(n)) = (self.opts.quiet, page["next_offset"].as_u64()) {
                        let shown = n as usize - page["offset"].as_u64().unwrap_or(0) as usize;
                        footer = self.style().dim(&format!(
                            "{shown} of {total} shown (--offset {n} for the next page)"
                        )) + "\n";
                    }
                }
            }
            Some(Body::Doc { value, human }) => {
                // --fields still has to be valid for a document, even though the text is printed as written
                self.select_doc_fields(value)?;
                if !human.is_empty() {
                    text = if human.ends_with('\n') {
                        human
                    } else {
                        human + "\n"
                    };
                }
            }
            None => {}
        }
        self.write_human(&format!("{text}{footer}"))?;
        self.stderr_notes();
        Ok(())
    }

    /// With `--fields`, keep those columns (a key that is no column but is in the rows becomes a plain column).
    fn pick_columns(&self, cols: Vec<Col>, rows: &[Row]) -> CliResult<Vec<Col>> {
        let Some(fields) = &self.opts.fields else {
            return Ok(cols);
        };
        let mut known: Vec<&str> = cols.iter().map(|c| c.key).collect();
        if let Some(r) = rows.first() {
            known.extend(r.keys().map(String::as_str));
        }
        check_fields(fields, known.iter().copied())?;
        Ok(fields
            .iter()
            .map(|f| {
                cols.iter()
                    .find(|c| c.key == f)
                    .cloned()
                    .unwrap_or_else(|| Col {
                        key: leak(f),
                        header: leak(&f.to_uppercase()),
                        right: false,
                        paint: None,
                    })
            })
            .collect())
    }

    fn write_human(&mut self, text: &str) -> CliResult {
        if text.is_empty() {
            return Ok(());
        }
        if self.opts.pager && text.lines().count() > page_threshold() && pipe_to_pager(text) {
            return Ok(());
        }
        self.out.write_all(text.as_bytes())?;
        Ok(())
    }

    fn stderr_notes(&mut self) {
        self.stderr_notes_warnings_only();
        if self.opts.quiet || self.opts.format != Format::Human {
            return;
        }
        let s = self.err_style();
        for h in std::mem::take(&mut self.hints) {
            let _ = writeln!(self.err, "{} {h}", s.dim("next:"));
        }
    }

    fn stderr_notes_warnings_only(&mut self) {
        if self.opts.format == Format::Json {
            return;
        }
        let s = self.err_style();
        for (c, m) in std::mem::take(&mut self.warnings) {
            let _ = writeln!(self.err, "{} {m}", s.yellow(&format!("warning[{c}]")));
        }
    }
}

fn check_fields<'a>(wanted: &[String], available: impl Iterator<Item = &'a str>) -> CliResult {
    let available: Vec<&str> = available.collect();
    for f in wanted {
        if !available.contains(&f.as_str()) {
            return Err(
                CliError::invalid_input(format!("unknown field '{f}' for --fields"))
                    .hint(format!("available: {}", available.join(", "))),
            );
        }
    }
    Ok(())
}

/// Column keys outlive the call that builds them; ad-hoc `--fields` columns are tiny and few, so leaking them is fine for a CLI process.
fn leak(s: &str) -> &'static str {
    Box::leak(s.to_string().into_boxed_str())
}

fn cell(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.replace('\n', " "),
        Some(Value::Bool(b)) => {
            if *b {
                "yes".into()
            } else {
                "no".into()
            }
        }
        Some(Value::Array(a)) => a
            .iter()
            .map(|x| cell(Some(x)))
            .collect::<Vec<_>>()
            .join(","),
        Some(other) => other.to_string(),
    }
}

/// Column-aligned table. Padding is computed on the plain text and colour is added afterwards, so escape codes never break alignment.
pub fn render_table(cols: &[Col], rows: &[Row], style: Style) -> String {
    let cells: Vec<Vec<String>> = rows
        .iter()
        .map(|r| cols.iter().map(|c| cell(r.get(c.key))).collect())
        .collect();
    let widths: Vec<usize> = cols
        .iter()
        .enumerate()
        .map(|(i, c)| {
            cells
                .iter()
                .map(|r| r[i].chars().count())
                .chain([c.header.chars().count()])
                .max()
                .unwrap_or(0)
        })
        .collect();
    let line = |texts: Vec<(String, Paint)>| -> String {
        let n = texts.len();
        let parts: Vec<String> = texts
            .into_iter()
            .enumerate()
            .map(|(i, (t, p))| {
                let pad = widths[i] - t.chars().count();
                let last = i + 1 == n;
                let (l, r) = if cols[i].right {
                    (pad, 0)
                } else if last {
                    (0, 0)
                } else {
                    (0, pad)
                };
                format!("{}{}{}", " ".repeat(l), style.paint(p, &t), " ".repeat(r))
            })
            .collect();
        parts.join("  ")
    };
    let mut out = line(
        cols.iter()
            .map(|c| (c.header.to_string(), Paint::Dim))
            .collect(),
    );
    out.push('\n');
    for r in &cells {
        out.push_str(&line(
            r.iter()
                .enumerate()
                .map(|(i, t)| (t.clone(), cols[i].paint.map_or(Paint::Plain, |f| f(t))))
                .collect(),
        ));
        out.push('\n');
    }
    out
}

/// Runs `$PAGER` (default `less -FRX`) with `text` on its stdin. False when no pager could be started, so the caller prints directly.
fn pipe_to_pager(text: &str) -> bool {
    let pager = std::env::var("PAGER")
        .ok()
        .filter(|p| !p.trim().is_empty())
        .unwrap_or_else(|| "less -FRX".into());
    pipe_to(&pager, text)
}

fn pipe_to(pager: &str, text: &str) -> bool {
    use std::process::{Command, Stdio};
    let Ok(mut child) = Command::new("sh")
        .arg("-c")
        .arg(pager)
        .stdin(Stdio::piped())
        .spawn()
    else {
        return false;
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(text.as_bytes());
    }
    // `sh` always starts: 126 and 127 are how it says the pager itself did not.
    child
        .wait()
        .is_ok_and(|status| !matches!(status.code(), Some(126 | 127)))
}

/// Test and embedding helper: a writer whose bytes can be read back.
#[derive(Clone, Default)]
pub struct SharedBuf(pub std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl SharedBuf {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}
impl Write for SharedBuf {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// An `Output` that writes into memory: `(output, stdout, stderr)`.
pub fn buffered(opts: Options, command: &str) -> (Output, SharedBuf, SharedBuf) {
    let (o, e) = (SharedBuf::default(), SharedBuf::default());
    (
        Output::new(opts, command, Box::new(o.clone()), Box::new(e.clone())),
        o,
        e,
    )
}

/// Builds a [`Row`] from `(key, value)` pairs in column order.
#[macro_export]
macro_rules! row {
    ($($k:expr => $v:expr),* $(,)?) => {{
        let mut r = $crate::output::Row::new();
        $( r.insert($k.to_string(), ::serde_json::json!($v)); )*
        r
    }};
}

#[cfg(test)]
mod pager_tests {
    use super::pipe_to;

    #[test]
    fn a_pager_that_does_not_start_is_reported_so_the_text_is_printed_directly() {
        assert!(!pipe_to("no-such-pager-for-perusal", "text\n"));
        assert!(pipe_to("cat > /dev/null", "text\n"));
        assert!(pipe_to("exit 1", "text\n")); // it ran: do not print the text a second time
    }
}
