//! Command-line flags with the semantics of the established CLI: `-x` and
//! `--x` are equal, `=value` is accepted and the first other word ends the flags.
use crate::{err, out};
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Switch,
    Text,
    Number,
}

pub struct Spec {
    /// Every name of a flag, separated by `|`; values are read by the first.
    pub flags: &'static [(&'static str, Kind)],
    pub help: &'static str,
    /// Where a mistake is reported, and where the help goes.
    pub errors_to_stdout: bool,
    pub help_to_stdout: bool,
}

#[derive(Default, Debug)]
pub struct Flags {
    values: BTreeMap<&'static str, Vec<String>>,
    pub rest: Vec<String>,
}

impl Flags {
    pub fn text(&self, name: &str) -> &str {
        self.all(name).last().map_or("", String::as_str)
    }
    pub fn all(&self, name: &str) -> &[String] {
        self.values.get(name).map_or(&[], Vec::as_slice)
    }
    pub fn on(&self, name: &str) -> bool {
        self.text(name) == "true"
    }
}

/// `Err` holds the exit status: help was shown or the flags are wrong.
pub fn parse(spec: &Spec, args: &[String]) -> Result<Flags, i32> {
    let print = |to_stdout: bool, text: &str| {
        if to_stdout {
            out!("{text}")
        } else {
            err!("{text}")
        }
    };
    read(spec.flags, args).map_err(|mistake| {
        if let Some(text) = &mistake {
            print(spec.errors_to_stdout, &format!("{text}\n"));
        }
        print(spec.help_to_stdout, spec.help);
        if mistake.is_some() { 2 } else { 0 }
    })
}

/// `Err(None)` asks for help.
fn read(known: &[(&'static str, Kind)], args: &[String]) -> Result<Flags, Option<String>> {
    let mut flags = Flags::default();
    let mut args = args.iter();
    while let Some(arg) = args.as_slice().first() {
        let Some(name) = arg.strip_prefix('-').filter(|n| !n.is_empty()) else {
            break;
        };
        args.next();
        if name == "-" {
            break;
        }
        let name = name.strip_prefix('-').unwrap_or(name);
        if name.starts_with(['-', '=']) {
            return Err(Some(format!("bad flag syntax: {arg}")));
        }
        let (name, value) = match name.split_once('=') {
            Some((name, value)) => (name, Some(value.to_owned())),
            None => (name, None),
        };
        let found = known
            .iter()
            .find(|(names, _)| names.split('|').any(|n| n == name));
        let Some((names, kind)) = found else {
            return Err(match name {
                "h" | "help" => None,
                _ => Some(format!("flag provided but not defined: -{name}")),
            });
        };
        let value = match (kind, value) {
            (Kind::Switch, None) => "true".to_owned(),
            (Kind::Switch, Some(value)) => match value.as_str() {
                "1" | "t" | "T" | "true" | "TRUE" | "True" => "true".to_owned(),
                "0" | "f" | "F" | "false" | "FALSE" | "False" => "false".to_owned(),
                _ => {
                    return Err(Some(format!(
                        "invalid boolean value {value:?} for -{name}: parse error"
                    )));
                }
            },
            (_, value) => match value.or_else(|| args.next().cloned()) {
                Some(value) => value,
                None => return Err(Some(format!("flag needs an argument: -{name}"))),
            },
        };
        if *kind == Kind::Number && value.parse::<i64>().is_err() {
            return Err(Some(format!(
                "invalid value {value:?} for flag -{name}: parse error"
            )));
        }
        let key = names.split('|').next().unwrap_or(names);
        flags.values.entry(key).or_default().push(value);
    }
    flags.rest = args.cloned().collect();
    Ok(flags)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KNOWN: &[(&str, Kind)] = &[
        ("file|f", Kind::Text),
        ("yes|y", Kind::Switch),
        ("schema", Kind::Number),
    ];
    fn read_line(line: &str) -> Result<Flags, Option<String>> {
        let args: Vec<_> = line.split_whitespace().map(str::to_owned).collect();
        read(KNOWN, &args)
    }

    #[test]
    fn flags_end_at_the_first_other_word() {
        let flags = read_line("-f a --file=b=c --yes --schema -3 status -y").unwrap();
        assert_eq!(flags.text("file"), "b=c");
        assert_eq!(flags.all("file").len(), 2);
        assert!(flags.on("yes"));
        assert_eq!(flags.text("schema"), "-3");
        assert_eq!(flags.rest, ["status", "-y"]);
        assert_eq!(read_line("-- -y").unwrap().rest, ["-y"]);
        assert_eq!(read_line("- -y").unwrap().rest, ["-", "-y"]);
        assert!(!read_line("--yes -y=false").unwrap().on("yes"));
    }

    #[test]
    fn mistakes_are_named() {
        assert_eq!(read_line("--help").unwrap_err(), None);
        for (line, message) in [
            ("--nope", "flag provided but not defined: -nope"),
            ("-f", "flag needs an argument: -f"),
            ("---f", "bad flag syntax: ---f"),
            (
                "-y=maybe",
                "invalid boolean value \"maybe\" for -y: parse error",
            ),
            (
                "--schema x",
                "invalid value \"x\" for flag -schema: parse error",
            ),
        ] {
            assert_eq!(read_line(line).unwrap_err().unwrap(), message);
        }
    }
}
