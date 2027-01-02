//! Structured log lines in the shape of backend/internal/logging.
//!
//! Values are numbers, flags, times or text compiled into the program. Names,
//! IDs, paths, URLs, credentials and provider answers therefore cannot be logged.

// Callers move over from eprintln! one subsystem at a time.

use chrono::{DateTime, SecondsFormat, Utc};
use std::{
    fmt::Write as _,
    io::Write,
    sync::{Arc, Mutex, PoisonError},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Debug,
    Info,
    Warn,
    Error,
}
impl Level {
    fn parse(level: &str) -> Self {
        match level.trim().to_ascii_lowercase().as_str() {
            "debug" => Self::Debug,
            "warn" | "warning" => Self::Warn,
            "error" => Self::Error,
            _ => Self::Info,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Debug => "DEBUG",
            Self::Info => "INFO",
            Self::Warn => "WARN",
            Self::Error => "ERROR",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Value {
    Bool(bool),
    Int(i64),
    Uint(u64),
    Static(&'static str),
    Time(DateTime<Utc>),
}
macro_rules! from {
    ($($kind:ty => $variant:ident),+ $(,)?) => {$(
        impl From<$kind> for Value {
            fn from(value: $kind) -> Self { Self::$variant(value) }
        }
    )+};
}
from! { bool => Bool, i64 => Int, u64 => Uint, &'static str => Static, DateTime<Utc> => Time }

#[derive(Clone)]
pub struct Logger {
    out: Arc<Mutex<dyn Write + Send>>,
    level: Level,
    text: bool,
}

impl Logger {
    /// Unknown levels fall back to info, unknown formats to JSON.
    pub fn new(out: impl Write + Send + 'static, level: &str, format: &str) -> Self {
        Self {
            out: Arc::new(Mutex::new(out)),
            level: Level::parse(level),
            text: format.eq_ignore_ascii_case("text"),
        }
    }
    #[cfg(test)]
    pub fn debug(&self, msg: &'static str, attrs: &[(&'static str, Value)]) {
        self.log(Level::Debug, msg, attrs);
    }
    pub fn info(&self, msg: &'static str, attrs: &[(&'static str, Value)]) {
        self.log(Level::Info, msg, attrs);
    }
    #[cfg(test)]
    pub fn warn(&self, msg: &'static str, attrs: &[(&'static str, Value)]) {
        self.log(Level::Warn, msg, attrs);
    }
    #[cfg(test)]
    pub fn error(&self, msg: &'static str, attrs: &[(&'static str, Value)]) {
        self.log(Level::Error, msg, attrs);
    }
    /// Write a notice an operator must find whatever level is configured.
    #[cfg(test)]
    pub fn always(&self, level: Level, msg: &'static str, attrs: &[(&'static str, Value)]) {
        self.write(level, msg, attrs);
    }

    /// Unlike the other methods this takes computed keys. Only the throughput
    /// summary needs them, and it joins them from static parts.
    pub(super) fn log(&self, level: Level, msg: &'static str, attrs: &[(&str, Value)]) {
        if level >= self.level {
            self.write(level, msg, attrs);
        }
    }

    fn write(&self, level: Level, msg: &'static str, attrs: &[(&str, Value)]) {
        let precision = if self.text {
            SecondsFormat::Millis
        } else {
            SecondsFormat::Nanos
        };
        let now = Utc::now().to_rfc3339_opts(precision, true);
        let version = option_env!("YTMDL_BUILD_VERSION").unwrap_or("dev");
        let head = [
            ("level", Value::Static(level.name())),
            ("msg", Value::Static(msg)),
            ("service", Value::Static("ytdm")),
            ("version", Value::Static(version)),
        ];
        let mut line = if self.text {
            format!("time={now}")
        } else {
            format!("{{\"time\":\"{now}\"")
        };
        for (key, value) in head.iter().chain(attrs) {
            let value = match *value {
                Value::Bool(v) => v.to_string(),
                Value::Int(v) => v.to_string(),
                Value::Uint(v) => v.to_string(),
                Value::Static(v) => self.string(v),
                Value::Time(v) => self.string(&v.to_rfc3339_opts(SecondsFormat::Secs, true)),
            };
            let key = self.string(key);
            let _ = if self.text {
                write!(line, " {key}={value}")
            } else {
                write!(line, ",{key}:{value}")
            };
        }
        line.push_str(if self.text { "\n" } else { "}\n" });
        let mut out = self.out.lock().unwrap_or_else(PoisonError::into_inner);
        // A closed log must not stop the server.
        let _ = out.write_all(line.as_bytes()).and_then(|()| out.flush());
    }

    fn string(&self, text: &str) -> String {
        let plain = |b: u8| b.is_ascii_graphic() && !matches!(b, b'"' | b'=' | b'\\');
        if self.text && !text.is_empty() && text.bytes().all(plain) {
            text.into()
        } else {
            serde_json::Value::from(text).to_string()
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[derive(Clone, Default)]
    pub(crate) struct Buffer(Arc<Mutex<Vec<u8>>>);
    impl Buffer {
        pub(crate) fn take(&self) -> String {
            String::from_utf8(std::mem::take(&mut *self.0.lock().unwrap())).unwrap()
        }
    }
    impl Write for Buffer {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().write(bytes)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn always_ignores_the_configured_level() {
        for (format, want) in [("json", r#""step":"setup""#), ("text", "step=setup")] {
            let buffer = Buffer::default();
            let logger = Logger::new(buffer.clone(), "error", format);
            logger.warn("filtered", &[]);
            assert_eq!(buffer.take(), "");
            logger.always(Level::Warn, "operator notice", &[("step", "setup".into())]);
            let out = buffer.take();
            for part in [want, "operator notice", "ytdm", "WARN"] {
                assert!(out.contains(part), "{format}: {part} missing in {out}");
            }
        }
    }

    #[test]
    fn levels_fall_back_to_info() {
        for (level, want) in [
            ("debug", 4),
            ("", 3),
            ("verbose", 3),
            (" Warning ", 2),
            ("WARN", 2),
            ("error", 1),
        ] {
            let buffer = Buffer::default();
            let logger = Logger::new(buffer.clone(), level, "json");
            logger.debug("line", &[]);
            logger.info("line", &[]);
            logger.warn("line", &[]);
            logger.error("line", &[]);
            assert_eq!(buffer.take().lines().count(), want, "{level}");
        }
    }

    #[test]
    fn lines_match_the_go_handlers() {
        let attrs = [
            ("flag", true.into()),
            ("low", (-3_i64).into()),
            ("high", u64::MAX.into()),
            ("at", DateTime::UNIX_EPOCH.into()),
            ("quoted", "a \"b\"=c\n".into()),
            ("empty", "".into()),
        ];
        let buffer = Buffer::default();
        Logger::new(buffer.clone(), "info", "unknown").info("two words", &attrs);
        let out = buffer.take();
        serde_json::from_str::<serde_json::Value>(&out).unwrap();
        let (_, tail) = out.split_once(r#","level""#).unwrap();
        assert_eq!(
            tail,
            concat!(
                r#":"INFO","msg":"two words","service":"ytdm","version":"dev","flag":true,"low":-3,"#,
                r#""high":18446744073709551615,"at":"1970-01-01T00:00:00Z","#,
                r#""quoted":"a \"b\"=c\n","empty":""}"#,
                "\n"
            )
            .replace(
                "\"dev\"",
                &format!("{:?}", option_env!("YTMDL_BUILD_VERSION").unwrap_or("dev"))
            )
        );
        Logger::new(buffer.clone(), "info", "TEXT").info("two words", &attrs);
        let out = buffer.take();
        assert!(out.starts_with("time="));
        let (_, tail) = out.split_once(" flag=").unwrap();
        assert_eq!(
            tail,
            concat!(
                "true low=-3 high=18446744073709551615 at=1970-01-01T00:00:00Z ",
                r#"quoted="a \"b\"=c\n" empty="""#,
                "\n"
            )
        );
        assert!(out.contains(r#" level=INFO msg="two words" service=ytdm "#));
    }
}
