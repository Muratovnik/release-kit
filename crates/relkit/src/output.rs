//! The result envelope and JSON written as the reference writes it.
//!
//! The envelope's fields and their order are the contract of `docs/cli-json.md`. Its
//! text is what Python's `json.dumps` writes with its defaults: `", "` and `": "`
//! between items, keys in insertion order, every character outside printable ASCII
//! escaped (astral characters as a surrogate pair), and floats as Python's `repr`.
//!
//! It also writes the stage lines a long command leaves on standard error and the report
//! of how long each stage took.

use std::fmt::Write as _;
use std::io::Write;
use std::sync::Mutex;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use serde_json::{Map, Number, Value};

/// The envelope's schema; consumers check it before reading anything else.
pub const SCHEMA_VERSION: u32 = 1;

/// The release-kit version this build reports: the package's own.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The status word of the envelope for an exit code.
pub fn status(exit_code: u8) -> &'static str {
    match exit_code {
        0 => "ok",
        1 => "failed",
        2 => "refused",
        _ => "pending",
    }
}

/// What a command reports besides its exit code, gathered while it runs.
#[derive(Debug, Default)]
pub struct Report {
    pub data: Map<String, Value>,
    pub errors: Vec<Value>,
    pub warnings: Vec<Value>,
    pub next_action: Option<Vec<String>>,
}

impl Report {
    /// Record an error by its stable code and a message for a person.
    pub fn error(&mut self, code: &str, message: impl Into<String>) {
        self.error_at(code, message, []);
    }

    /// Record an error with the fields that locate it, such as `path` and `line`, after
    /// its code and message.
    pub fn error_at<'a>(
        &mut self,
        code: &str,
        message: impl Into<String>,
        location: impl IntoIterator<Item = (&'a str, Value)>,
    ) {
        let mut error = Map::new();
        error.insert("code".into(), code.into());
        error.insert("message".into(), message.into().into());
        for (name, value) in location {
            error.insert(name.into(), value);
        }
        self.errors.push(Value::Object(error));
    }

    /// The envelope for `command` run in `root`; a failure without an error of its own
    /// gets one, so a consumer never sees a failed status with no reason.
    pub fn envelope(mut self, command: &[&str], root: Option<&str>, exit_code: u8) -> Value {
        if exit_code != 0 && self.errors.is_empty() {
            self.error(
                "command_failed",
                "Command did not complete successfully; see stderr",
            );
        }
        let mut envelope = Map::new();
        envelope.insert("schema_version".into(), SCHEMA_VERSION.into());
        envelope.insert("tool_version".into(), VERSION.into());
        envelope.insert("command".into(), command.into());
        envelope.insert("root".into(), root.into());
        envelope.insert("status".into(), status(exit_code).into());
        envelope.insert("exit_code".into(), exit_code.into());
        envelope.insert("data".into(), Value::Object(self.data));
        envelope.insert("errors".into(), Value::Array(self.errors));
        envelope.insert("warnings".into(), Value::Array(self.warnings));
        envelope.insert("next_action".into(), self.next_action.into());
        Value::Object(envelope)
    }
}

/// `value` as Python's `json.dumps(value)` writes it.
pub fn dumps(value: &Value) -> String {
    let mut text = String::new();
    write_value(&mut text, value);
    text
}

fn write_value(text: &mut String, value: &Value) {
    match value {
        Value::Null => text.push_str("null"),
        Value::Bool(true) => text.push_str("true"),
        Value::Bool(false) => text.push_str("false"),
        Value::Number(number) => write_number(text, number),
        Value::String(string) => write_string(text, string),
        Value::Array(items) => {
            text.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    text.push_str(", ");
                }
                write_value(text, item);
            }
            text.push(']');
        }
        Value::Object(fields) => {
            text.push('{');
            for (index, (name, field)) in fields.iter().enumerate() {
                if index > 0 {
                    text.push_str(", ");
                }
                write_string(text, name);
                text.push_str(": ");
                write_value(text, field);
            }
            text.push('}');
        }
    }
}

pub(crate) fn write_number(text: &mut String, number: &Number) {
    if let Some(integer) = number.as_u64() {
        let _ = write!(text, "{integer}");
    } else if let Some(integer) = number.as_i64() {
        let _ = write!(text, "{integer}");
    } else if let Some(float) = number.as_f64() {
        text.push_str(&float_repr(float));
    }
}

/// Python's `repr` of a float: the shortest digits that read back as the same value,
/// positional while the decimal point falls within 16 digits of the first one, and in
/// exponent form with a signed exponent of at least two digits otherwise.
fn float_repr(value: f64) -> String {
    if value.is_nan() {
        return "NaN".into();
    }
    if value.is_infinite() {
        return if value > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    // Rust's `{:e}` writes the same shortest round-trip digits as `d.ddde<exponent>`.
    let scientific = format!("{:e}", value.abs());
    let (mantissa, exponent) = scientific
        .split_once('e')
        .expect("an exponent in the {:e} form");
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let exponent: i32 = exponent.parse().expect("a decimal exponent");
    // Where the decimal point falls, counted from the left of the digits.
    let point = exponent + 1;
    let sign = if value.is_sign_negative() { "-" } else { "" };
    let count = digits.len() as i32;
    let body = if point <= -4 || point > 16 {
        let (first, rest) = digits.split_at(1);
        let fraction = if rest.is_empty() {
            String::new()
        } else {
            format!(".{rest}")
        };
        let exponent_sign = if exponent < 0 { '-' } else { '+' };
        format!("{first}{fraction}e{exponent_sign}{:02}", exponent.abs())
    } else if point <= 0 {
        format!("0.{}{digits}", "0".repeat(point.unsigned_abs() as usize))
    } else if point < count {
        let (whole, fraction) = digits.split_at(point as usize);
        format!("{whole}.{fraction}")
    } else {
        format!("{digits}{}.0", "0".repeat((point - count) as usize))
    };
    format!("{sign}{body}")
}

pub(crate) fn write_string(text: &mut String, string: &str) {
    text.push('"');
    for character in string.chars() {
        match character {
            '"' => text.push_str("\\\""),
            '\\' => text.push_str("\\\\"),
            '\n' => text.push_str("\\n"),
            '\r' => text.push_str("\\r"),
            '\t' => text.push_str("\\t"),
            '\u{8}' => text.push_str("\\b"),
            '\u{c}' => text.push_str("\\f"),
            ' '..='~' => text.push(character),
            _ => {
                let mut units = [0u16; 2];
                for unit in character.encode_utf16(&mut units) {
                    let _ = write!(text, "\\u{unit:04x}");
                }
            }
        }
    }
    text.push('"');
}

// Stage lines and timing.
//
// An agent or CI job drives relkit through a pipe and reads the result later. Without
// times a long gap between two steps cannot be attributed, and a silent stage cannot be
// told from a hung one. A stage writes one line when it starts, one when it ends and,
// while it runs, a heartbeat at least every `HEARTBEAT`:
//
//     [2026-10-16T12:34:56+03:00] stage betterleaks: start
//     [2026-10-16T12:35:26+03:00] stage betterleaks: running (30s)
//     [2026-10-16T12:35:41+03:00] stage betterleaks: done (45.2s)

/// The longest silence while a stage runs.
pub const HEARTBEAT: Duration = Duration::from_secs(30);

/// Local time with its UTC offset, to the second: `2026-10-16T12:34:56+03:00`.
pub fn timestamp() -> String {
    jiff::ZonedDateTime::now()
        .strftime("%Y-%m-%dT%H:%M:%S%:z")
        .to_string()
}

/// How long one stage took, and whether it ran beside the stages of the thread that made
/// the log, in which case stage times do not add up to the elapsed time.
#[derive(Debug, Clone, PartialEq)]
pub struct Timing {
    pub name: String,
    pub seconds: f64,
    pub concurrent: bool,
}

/// The handle a stage's work receives; `fail` marks a stage that ended without an error
/// of its own, such as an engine's operational exit code.
#[derive(Debug, Default)]
pub struct Stage {
    failed: bool,
}

impl Stage {
    pub fn fail(&mut self) {
        self.failed = true;
    }
}

type Sink = Box<dyn Write + Send>;

/// Writes stage lines to one sink and keeps each ended stage's time.
pub struct StageLog {
    sink: Mutex<Sink>,
    heartbeat: Option<Duration>,
    now: fn() -> String,
    owner: ThreadId,
    finished: Mutex<Vec<Timing>>,
}

impl Default for StageLog {
    fn default() -> StageLog {
        StageLog::new(Box::new(std::io::stderr()), Some(HEARTBEAT), timestamp)
    }
}

impl StageLog {
    /// A log writing to `sink`, with a heartbeat after each `heartbeat` of silence and
    /// line times from `now`. The thread that makes it is the owner.
    pub fn new(sink: Sink, heartbeat: Option<Duration>, now: fn() -> String) -> StageLog {
        StageLog {
            sink: Mutex::new(sink),
            heartbeat: heartbeat.filter(|period| !period.is_zero()),
            now,
            owner: std::thread::current().id(),
            finished: Mutex::new(Vec::new()),
        }
    }

    /// Every stage that has ended, in the order they ended.
    pub fn timings(&self) -> Vec<Timing> {
        self.finished.lock().expect("the timings").clone()
    }

    fn write(&self, text: &str) {
        let line = format!("[{}] {text}\n", (self.now)());
        let mut sink = self.sink.lock().expect("the stage sink");
        // A closed sink is its reader's choice; the stage still runs.
        let _ = sink.write_all(line.as_bytes()).and_then(|()| sink.flush());
    }

    /// Run `work` as the stage `name` and return what it returns. An error, or a call
    /// of [`Stage::fail`], ends the stage as failed.
    pub fn stage<T, E>(
        &self,
        name: &str,
        work: impl FnOnce(&mut Stage) -> Result<T, E>,
    ) -> Result<T, E> {
        let started = Instant::now();
        let mut handle = Stage::default();
        self.write(&format!("stage {name}: start"));
        let outcome = std::thread::scope(|scope| {
            let (stop, stopped) = mpsc::channel::<()>();
            if let Some(period) = self.heartbeat {
                scope.spawn(move || {
                    while let Err(RecvTimeoutError::Timeout) = stopped.recv_timeout(period) {
                        let running = started.elapsed().as_secs();
                        self.write(&format!("stage {name}: running ({running}s)"));
                    }
                });
            }
            let outcome = work(&mut handle);
            drop(stop);
            outcome
        });
        if outcome.is_err() {
            handle.fail();
        }
        let seconds = started.elapsed().as_secs_f64();
        self.finished.lock().expect("the timings").push(Timing {
            name: name.to_owned(),
            seconds,
            concurrent: std::thread::current().id() != self.owner,
        });
        let ended = if handle.failed { "failed" } else { "done" };
        self.write(&format!("stage {name}: {ended} ({seconds:.1}s)"));
        outcome
    }
}

/// `value` rounded to one decimal as Python's `round(value, 1)` rounds it: the nearest
/// decimal to the exact binary value, ties to even.
pub fn round_tenth(value: f64) -> f64 {
    format!("{value:.1}")
        .parse()
        .expect("a formatted float reads back")
}

/// `data.timing`: the wall time and each stage's, in the order they ended.
pub fn timing_data(elapsed: f64, timings: &[Timing]) -> Value {
    let stages: Vec<Value> = timings
        .iter()
        .map(|timing| {
            let mut stage = Map::new();
            stage.insert("name".into(), timing.name.clone().into());
            stage.insert("seconds".into(), round_tenth(timing.seconds).into());
            stage.insert("concurrent".into(), timing.concurrent.into());
            Value::Object(stage)
        })
        .collect();
    let mut timing = Map::new();
    timing.insert("elapsed_seconds".into(), round_tenth(elapsed).into());
    timing.insert("stages".into(), Value::Array(stages));
    Value::Object(timing)
}

/// `relkit audit: 3.2s elapsed; provision 0.1s, snapshot 0.4s; at the same time:
/// policy-rules 1.0s`. Stages that ran beside the others are named apart, so a reader
/// who adds up stage times does not take the sum for the elapsed time.
pub fn timing_line(elapsed: f64, timings: &[Timing]) -> String {
    let listed = |concurrent: bool| {
        timings
            .iter()
            .filter(|timing| timing.concurrent == concurrent)
            .map(|timing| format!("{} {:.1}s", timing.name, timing.seconds))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut line = format!("relkit audit: {elapsed:.1}s elapsed");
    let sequential = listed(false);
    if !sequential.is_empty() {
        line.push_str("; ");
        line.push_str(&sequential);
    }
    let concurrent = listed(true);
    if !concurrent.is_empty() {
        line.push_str("; at the same time: ");
        line.push_str(&concurrent);
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // Every expected text below is what CPython 3.15.2 printed for `json.dumps` of the
    // same value; the script that produced them builds each value literally.

    #[test]
    fn scalars_and_integers_at_both_ends_of_their_range() {
        let value = json!([null, true, false, 0, -1, u64::MAX, i64::MIN]);
        assert_eq!(
            dumps(&value),
            r#"[null, true, false, 0, -1, 18446744073709551615, -9223372036854775808]"#
        );
    }

    #[test]
    fn floats_are_written_as_python_repr() {
        let value = json!([
            0.0,
            -0.0,
            1.0,
            0.1,
            0.5,
            2.5,
            123.456,
            1e15,
            1234567890123456.0,
            1e16,
            1.5e16,
            1e22,
            0.0001,
            0.00012,
            1e-05,
            1.5e-07,
            5e-324,
            1.7976931348623157e308,
            12.0,
            6.02214,
            100.0,
            1e100
        ]);
        assert_eq!(
            dumps(&value),
            r#"[0.0, -0.0, 1.0, 0.1, 0.5, 2.5, 123.456, 1000000000000000.0, 1234567890123456.0, 1e+16, 1.5e+16, 1e+22, 0.0001, 0.00012, 1e-05, 1.5e-07, 5e-324, 1.7976931348623157e+308, 12.0, 6.02214, 100.0, 1e+100]"#
        );
    }

    #[test]
    fn strings_escape_everything_outside_printable_ascii() {
        let value = json!([
            "",
            "plain /slash/",
            "quote \" and backslash \\",
            "\u{8}\u{c}\n\r\t",
            "\u{0}\u{1}\u{1f}\u{7f}",
            "caf\u{e9} \u{20ac} \u{800} \u{ffff}",
            "\u{1f600} \u{10000} \u{10ffff}"
        ]);
        assert_eq!(
            dumps(&value),
            r#"["", "plain /slash/", "quote \" and backslash \\", "\b\f\n\r\t", "\u0000\u0001\u001f\u007f", "caf\u00e9 \u20ac \u0800 \uffff", "\ud83d\ude00 \ud800\udc00 \udbff\udfff"]"#
        );
    }

    #[test]
    fn objects_keep_insertion_order_and_python_separators() {
        let value = json!({"b": [], "a": {}, "z": [1, {"y": null, "x": [true]}], "": "empty key"});
        assert_eq!(
            dumps(&value),
            r#"{"b": [], "a": {}, "z": [1, {"y": null, "x": [true]}], "": "empty key"}"#
        );
    }

    #[test]
    fn the_envelope_has_the_contract_fields_in_order() {
        let mut report = Report::default();
        report.data.insert(
            "engines".into(),
            json!({"betterleaks": "1.8.1", "lychee": "0.24.2"}),
        );
        let text = dumps(&report.envelope(&["version"], None, 0));
        let expected = r#"{"schema_version": 1, "tool_version": "0.37.0", "command": ["version"], "root": null, "status": "ok", "exit_code": 0, "data": {"engines": {"betterleaks": "1.8.1", "lychee": "0.24.2"}}, "errors": [], "warnings": [], "next_action": null}"#;
        // The version is the declared one, whatever it is when the test runs.
        assert_eq!(text, expected.replace("0.37.0", VERSION));
    }

    #[test]
    fn a_failure_without_an_error_gets_the_generic_one() {
        let value = Report::default().envelope(&["audit"], Some("/repository"), 1);
        assert_eq!(value["status"], "failed");
        assert_eq!(value["errors"][0]["code"], "command_failed");

        let mut report = Report::default();
        report.error("invalid_arguments", "unexpected argument");
        let value = report.envelope(&[], None, 2);
        assert_eq!(value["status"], "refused");
        assert_eq!(value["errors"].as_array().map(Vec::len), Some(1));
    }

    /// A sink a test reads back.
    #[derive(Clone, Default)]
    struct Lines(std::sync::Arc<Mutex<Vec<u8>>>);

    impl Write for Lines {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().expect("lines").extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Lines {
        fn text(&self) -> String {
            String::from_utf8(self.0.lock().expect("lines").clone()).expect("UTF-8")
        }
    }

    fn fixed_time() -> String {
        "2026-10-16T12:34:56+03:00".into()
    }

    #[test]
    fn a_stage_writes_its_start_and_end_and_keeps_its_time() {
        let lines = Lines::default();
        let log = StageLog::new(Box::new(lines.clone()), None, fixed_time);
        let value: Result<u8, ()> = log.stage("snapshot", |_| Ok(7));
        assert_eq!(value, Ok(7));
        let failed: Result<(), &str> = log.stage("betterleaks", |stage| {
            stage.fail();
            Ok(())
        });
        assert!(failed.is_ok());
        let raised: Result<(), &str> = log.stage("lychee", |_| Err("broken"));
        assert_eq!(raised, Err("broken"));
        let text = lines.text();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 6, "{text}");
        assert_eq!(
            lines[0],
            "[2026-10-16T12:34:56+03:00] stage snapshot: start"
        );
        assert!(lines[1].starts_with("[2026-10-16T12:34:56+03:00] stage snapshot: done ("));
        assert!(lines[3].starts_with("[2026-10-16T12:34:56+03:00] stage betterleaks: failed ("));
        assert!(lines[5].starts_with("[2026-10-16T12:34:56+03:00] stage lychee: failed ("));
        assert!(lines[5].ends_with("s)"));
        let names: Vec<_> = log
            .timings()
            .into_iter()
            .map(|timing| timing.name)
            .collect();
        assert_eq!(names, ["snapshot", "betterleaks", "lychee"]);
    }

    #[test]
    fn a_long_stage_writes_heartbeats_and_a_stage_on_another_thread_is_concurrent() {
        let lines = Lines::default();
        let log = StageLog::new(
            Box::new(lines.clone()),
            Some(Duration::from_millis(20)),
            fixed_time,
        );
        std::thread::scope(|scope| {
            scope
                .spawn(|| {
                    log.stage("policy-rules", |_| {
                        // Run until two heartbeats are written, not for a fixed time: a
                        // loaded runner may wake the heartbeat thread only once in 110 ms.
                        let deadline = Instant::now() + Duration::from_secs(10);
                        while lines
                            .text()
                            .matches("stage policy-rules: running (")
                            .count()
                            < 2
                            && Instant::now() < deadline
                        {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Ok::<(), ()>(())
                    })
                })
                .join()
                .expect("stage thread")
        })
        .expect("stage");
        let text = lines.text();
        let beats = text.matches("stage policy-rules: running (").count();
        assert!(beats >= 2, "{text}");
        assert!(log.timings()[0].concurrent);
        let _: Result<(), ()> = log.stage("provision", |_| Ok(()));
        assert!(!log.timings()[1].concurrent);
    }

    #[test]
    fn the_timestamp_is_local_time_with_its_offset() {
        let stamp = timestamp();
        let bytes = stamp.as_bytes();
        assert_eq!(stamp.len(), 25, "{stamp}");
        assert_eq!(
            (
                bytes[4], bytes[7], bytes[10], bytes[13], bytes[16], bytes[22]
            ),
            (b'-', b'-', b'T', b':', b':', b':')
        );
        assert!(matches!(bytes[19], b'+' | b'-'), "{stamp}");
    }

    #[test]
    fn timing_is_reported_as_the_reference_reports_it() {
        let timing = |name: &str, seconds: f64, concurrent: bool| Timing {
            name: name.into(),
            seconds,
            concurrent,
        };
        let timings = [
            timing("provision", 0.25, false),
            timing("policy-rules", 1.04, true),
            timing("snapshot", 0.35, false),
        ];
        // What CPython 3.15.2 printed for the reference's line and for json.dumps of its
        // data, from the same values.
        assert_eq!(
            timing_line(2.05, &timings),
            "relkit audit: 2.0s elapsed; provision 0.2s, snapshot 0.3s; at the same time: policy-rules 1.0s"
        );
        assert_eq!(
            dumps(&timing_data(2.05, &timings)),
            r#"{"elapsed_seconds": 2.0, "stages": [{"name": "provision", "seconds": 0.2, "concurrent": false}, {"name": "policy-rules", "seconds": 1.0, "concurrent": true}, {"name": "snapshot", "seconds": 0.3, "concurrent": false}]}"#
        );
        assert_eq!(timing_line(0.0, &[]), "relkit audit: 0.0s elapsed");
    }
}
