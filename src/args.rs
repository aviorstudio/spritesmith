//! Argument parsing: flags may appear anywhere; `--` ends them; `-` is a positional (stdin).
use crate::{Result, output::usage};
use std::collections::{BTreeMap, BTreeSet};

/// Flags that take a value.
const VALUE_FLAGS: &[&str] = &[
    "api",
    "out",
    "since",
    "base-revision",
    "parts",
    "query",
    "frame",
    "id",
    "name",
    "sprite",
    "grip",
    "hull",
    "height",
    "width",
    "anchor-x",
    "anchor-y",
    "dir",
    "batch",
    "session",
    "summary",
    "expected-revision",
    "clip",
    "asset",
    "before",
    "limit",
];
/// Flags that stand alone.
const SWITCHES: &[&str] = &[
    "json",
    "force",
    "help",
    "static",
    "no-browser",
    "reset",
    "confirm",
    "locked",
    "propose",
    "preview",
];

#[derive(Default, Debug)]
pub struct Parsed {
    pub words: Vec<String>,
    values: BTreeMap<String, String>,
    switches: BTreeSet<String>,
}

impl Parsed {
    pub fn parse(args: &[String]) -> Result<Parsed> {
        let mut parsed = Parsed::default();
        let mut index = 0;
        while index < args.len() {
            let arg = &args[index];
            index += 1;
            if arg == "--" {
                parsed.words.extend(args[index..].iter().cloned());
                break;
            }
            if arg == "-h" {
                parsed.switches.insert("help".into());
                continue;
            }
            if arg == "-" || !arg.starts_with('-') {
                parsed.words.push(arg.clone());
                continue;
            }
            let body = arg.trim_start_matches('-');
            let (name, inline) = match body.split_once('=') {
                Some((k, v)) => (k, Some(v.to_owned())),
                None => (body, None),
            };
            if SWITCHES.contains(&name) {
                if inline.is_some() {
                    return usage(format!("{arg} does not take a value"));
                }
                parsed.switches.insert(name.into());
            } else if VALUE_FLAGS.contains(&name) {
                let value = match inline {
                    Some(v) => v,
                    None => {
                        index += 1;
                        args.get(index - 1).cloned().ok_or_else(|| {
                            crate::output::Usage(format!("--{name} needs a value"))
                        })?
                    }
                };
                parsed.values.insert(name.into(), value);
            } else if name == "token" {
                return usage("use `spritesmith login` to sign in");
            } else {
                return usage(format!("unknown flag {name:?}"));
            }
        }
        Ok(parsed)
    }

    pub fn value(&self, name: &str) -> Option<&str> {
        self.values.get(name).map(String::as_str)
    }
    pub fn has(&self, name: &str) -> bool {
        self.switches.contains(name)
    }
    pub fn require(&self, name: &str) -> Result<&str> {
        self.value(name)
            .filter(|v| !v.is_empty())
            .ok_or_else(|| crate::output::Usage(format!("--{name} is required")).into())
    }
    pub fn number<T: std::str::FromStr + PartialOrd + From<u8>>(
        &self,
        name: &str,
    ) -> Result<Option<T>> {
        let Some(raw) = self.value(name) else {
            return Ok(None);
        };
        match raw.parse::<T>() {
            Ok(n) if n >= T::from(0) => Ok(Some(n)),
            _ => usage(format!(
                "--{name} must be a non-negative whole number, got {raw:?}"
            )),
        }
    }
    /// Names of every flag given, to check against a command's allowed set.
    pub fn used(&self) -> impl Iterator<Item = &str> {
        self.values
            .keys()
            .chain(self.switches.iter())
            .map(String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn parse(args: &[&str]) -> Result<Parsed> {
        Parsed::parse(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }
    #[test]
    fn flags_go_anywhere_and_dash_is_a_word() {
        let p = parse(&[
            "sprite",
            "put",
            "--base-revision",
            "4",
            "hero",
            "-",
            "--force",
            "--out=x.png",
        ])
        .unwrap();
        assert_eq!(p.words, ["sprite", "put", "hero", "-"]);
        assert_eq!(p.value("base-revision"), Some("4"));
        assert_eq!(p.value("out"), Some("x.png"));
        assert!(p.has("force") && !p.has("json"));
        assert_eq!(p.number::<u64>("base-revision").unwrap(), Some(4));
    }
    #[test]
    fn double_dash_ends_flags() {
        let p = parse(&["search", "--", "--odd"]).unwrap();
        assert_eq!(p.words, ["search", "--odd"]);
    }
    #[test]
    fn bad_syntax_is_a_usage_error() {
        for bad in [
            &["--nope"][..],
            &["--token", "s"],
            &["--out"],
            &["--json=1"],
        ] {
            let error = parse(bad).unwrap_err();
            assert!(
                error.downcast_ref::<crate::output::Usage>().is_some(),
                "{bad:?}"
            );
        }
        let p = parse(&["--frame", "x"]).unwrap();
        assert!(p.number::<u32>("frame").is_err());
        assert!(
            parse(&["--frame", "-1"])
                .unwrap()
                .number::<u32>("frame")
                .is_err()
        );
    }
    #[test]
    fn short_help_and_required() {
        let p = parse(&["anim", "-h"]).unwrap();
        assert!(p.has("help"));
        assert!(p.require("out").is_err());
    }
}
