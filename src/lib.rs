//! Command-line and config-file option parser.

use std::str::FromStr;

/// Reads a config file and returns its tokens as a flat argument list.
pub fn read_config_file(path: &str) -> std::io::Result<Vec<String>> {
    use std::io::BufRead;
    let file = std::fs::File::open(path)?;
    let mut reader = std::io::BufReader::new(file);
    let mut tokens = Vec::new();
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => tokenize_config_line(&line, &mut tokens),
        }
    }
    Ok(tokens)
}

/// Returns process arguments as lossy UTF-8 strings.
pub fn read_os_args() -> Vec<String> {
    std::env::args_os()
        .map(|a| String::from_utf8_lossy(a.as_encoded_bytes()).to_string())
        .collect()
}

fn tokenize_config_line(line: &str, tokens: &mut Vec<String>) {
    let mut chars = line.chars().peekable();
    let mut first = true;
    loop {
        while chars.peek().is_some_and(|c| matches!(c, ' ' | '\t')) {
            chars.next();
        }
        let Some(&next) = chars.peek() else {
            break;
        };
        if matches!(next, '#' | '\n' | '\r') {
            break;
        }
        let mut token = String::new();
        if first && next != '-' {
            token.push_str("--");
        }
        first = false;
        loop {
            let Some(&c) = chars.peek() else {
                break;
            };
            if matches!(c, '#' | ' ' | '\t' | '\n' | '\r') {
                break;
            }
            chars.next();
            match c {
                '"' => loop {
                    let Some(c) = chars.next() else {
                        break;
                    };
                    match c {
                        '"' => break,
                        '\\' => match chars.next() {
                            Some('"') => token.push('"'),
                            Some('\\') => token.push('\\'),
                            Some('n') => token.push('\n'),
                            Some('t') => token.push('\t'),
                            Some(c) => {
                                token.push('\\');
                                token.push(c);
                            }
                            None => {}
                        },
                        c => token.push(c),
                    }
                },
                '\'' => loop {
                    let Some(c) = chars.next() else {
                        break;
                    };
                    if c == '\'' {
                        break;
                    }
                    token.push(c);
                },
                c => token.push(c),
            }
        }
        tokens.push(token);
    }
}

fn ordinal_suffix(n: i32) -> &'static str {
    match n % 10 {
        1 => "st",
        2 => "nd",
        3 => "rd",
        _ => "th",
    }
}

/// Parser error.
#[derive(Debug)]
pub struct Error {
    message: String,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for Error {
    fn description(&self) -> &str {
        self.message.as_str()
    }
}

impl Error {
    fn invalid(arg: ArgDetails, reason: &str) -> Self {
        let single = matches!(arg.arg, Arg::Positional(_)) || arg.n == 1;
        if single {
            Self {
                message: format!("error parsing {}: {}", arg.name(), reason),
            }
        } else {
            Self {
                message: format!(
                    "error parsing {}{} value for {}: {}",
                    arg.n,
                    ordinal_suffix(arg.n as i32),
                    arg.name(),
                    reason,
                ),
            }
        }
    }

    /// Constructs an error with a custom message.
    pub fn new(message: String) -> Self {
        Self { message }
    }
}

/// Streaming parser for command-line flags, positional arguments, and config-file tokens.
pub struct OptionParser<'a> {
    raw_args: std::slice::Iter<'a, String>,
    raw_arg: Option<&'a str>,
    short_flag_idx: Option<usize>,
    long_flag_value: Option<&'a str>,
    positional_idx: usize,
    arg: ArgDetails<'a>,
    config_mode: bool,
}

impl<'a> OptionParser<'a> {
    fn new(args: &'a [String], config_mode: bool) -> Self {
        let mut parser = Self {
            raw_args: args.iter(),
            raw_arg: None,
            short_flag_idx: None,
            long_flag_value: None,
            positional_idx: 0,
            arg: ArgDetails {
                value: "",
                n: 0,
                arg: Arg::Positional(""),
                flag_type: FlagType::Short,
            },
            config_mode,
        };
        parser.next_arg();
        parser
    }

    fn next_arg(&mut self) {
        self.long_flag_value = None;
        self.short_flag_idx = None;
        self.raw_arg = self.raw_args.next().map(|arg| arg.as_str());
    }

    fn parse_named_flag(
        &mut self,
        arg: &'a str,
        name_start: usize,
        flag_type: FlagType,
    ) -> Result<Option<Arg<'a>>, Error> {
        if let Some((idx, _)) = arg.char_indices().find(|(_, c)| *c == '=') {
            let key = &arg[name_start..idx];
            let value = &arg[idx + 1..];
            self.arg = ArgDetails::flag(key, flag_type);
            self.long_flag_value = Some(value);
        } else {
            self.next_arg();
            self.arg = ArgDetails::flag(&arg[name_start..], flag_type);
        }
        Ok(Some(self.arg.arg))
    }
}

impl<'a> OptionParser<'a> {
    /// Returns a parser over CLI-style arguments.
    pub fn args(args: &'a [String]) -> Self {
        Self::new(args, false)
    }

    /// Returns a parser over config-file tokens.
    pub fn config(args: &'a [String]) -> Self {
        Self::new(args, true)
    }

    /// Returns whether this parser was constructed from config-file tokens.
    pub fn is_config(&self) -> bool {
        self.config_mode
    }

    /// Errors if the current option was supplied via a config file.
    pub fn cli_only(&self) -> Result<(), Error> {
        if self.config_mode {
            Err(Error::new(format!(
                "{} cannot be used as a config option",
                self.arg.name()
            )))
        } else {
            Ok(())
        }
    }

    /// Errors if the current option was supplied on the CLI.
    pub fn config_only(&self) -> Result<(), Error> {
        if !self.config_mode {
            Err(Error::new(format!(
                "{} cannot be used as a cli option",
                self.arg.value
            )))
        } else {
            Ok(())
        }
    }

    /// Advances to the next flag or positional argument, returning [`None`] at end of input.
    pub fn parse_arg(&mut self) -> Result<Option<Arg<'a>>, Error> {
        if let Some(short_flag_idx) = self.short_flag_idx {
            let arg = self.raw_arg.unwrap();
            if short_flag_idx < arg.len() {
                if arg[short_flag_idx..]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphabetic())
                {
                    let name = &arg[short_flag_idx..short_flag_idx + 1];
                    self.short_flag_idx = Some(short_flag_idx + 1);
                    self.arg = ArgDetails::flag(name, FlagType::Short);
                    return Ok(Some(self.arg.arg));
                } else {
                    return Err(Error::new(format!(
                        "unexpected value for {}",
                        self.arg.name()
                    )));
                }
            }
            self.next_arg();
        }
        if self.long_flag_value.is_some() {
            return Err(Error::new(format!(
                "unexpected value for {}",
                self.arg.name()
            )));
        }
        match self.raw_arg {
            None => Ok(None),
            Some(arg) => {
                if arg.starts_with("--") && arg.len() > 2 {
                    return self.parse_named_flag(arg, 2, FlagType::Long);
                } else if arg.starts_with("-")
                    && arg[1..].chars().next().is_some_and(|c| c.is_ascii_alphabetic())
                {
                    let name = &arg[1..2];
                    self.short_flag_idx = Some(2);
                    self.arg = ArgDetails::flag(name, FlagType::Short);
                    return Ok(Some(self.arg.arg));
                }
                if self.config_mode {
                    return Err(Error::new(format!(
                        "unexpected value for {}: {}",
                        self.arg.value, arg
                    )));
                }
                self.next_arg();
                self.positional_idx += 1;
                self.arg = ArgDetails::positional(arg, self.positional_idx);
                Ok(Some(self.arg.arg))
            }
        }
    }

    /// Consumes the next value for the current argument and parses it via [`FromStr`], returning [`None`] if absent.
    pub fn optional_value<T: FromStr>(&mut self) -> Result<Option<T>, Error>
    where
        <T as FromStr>::Err: std::error::Error + Send + Sync + 'static,
    {
        if let Arg::Positional(_) = self.arg.arg {
            if self.long_flag_value.is_some() {
                return Err(Error::new(format!(
                    "unexpected value for {}",
                    self.arg.name()
                )));
            }
            self.positional_idx += 1;
            self.arg.n = self.positional_idx;
        } else {
            self.arg.n += 1;
            if let Some(value) = self.long_flag_value {
                self.next_arg();
                return Ok(Some(T::from_str(value).map_err(|e| {
                    Error::invalid(self.arg, &e.to_string())
                })?));
            }
        }
        if let Some(short_flag_idx) = self.short_flag_idx {
            let arg = self.raw_arg.unwrap();
            if short_flag_idx < arg.len() {
                let mut chars = arg[short_flag_idx..].char_indices();
                chars.next();
                for (i, c) in chars {
                    if c.is_ascii_alphabetic() {
                        let value = T::from_str(&arg[short_flag_idx..short_flag_idx + i])
                            .map_err(|e| Error::invalid(self.arg, &e.to_string()))?;
                        self.short_flag_idx = Some(short_flag_idx + i);
                        return Ok(Some(value));
                    }
                }
                self.next_arg();
                return Ok(Some(T::from_str(&arg[short_flag_idx..]).map_err(
                    |e| Error::invalid(self.arg, &e.to_string()),
                )?));
            }
            self.next_arg();
        }
        if self.raw_arg.is_none() {
            self.next_arg();
        }
        if let Some(arg) = self.raw_arg {
            self.next_arg();
            return Ok(Some(T::from_str(arg).map_err(|e| {
                Error::invalid(self.arg, &e.to_string())
            })?));
        }
        Ok(None)
    }

    /// Like [`OptionParser::optional_value`] but errors when no value is available.
    pub fn parse_value<T: FromStr>(&mut self) -> Result<T, Error>
    where
        <T as FromStr>::Err: std::error::Error + Send + Sync + 'static,
    {
        match self.optional_value()? {
            Some(value) => Ok(value),
            None => Err(Error::invalid(self.arg, "no value provided")),
        }
    }

    /// Runs `callback` against `value` and converts a returned reason into an [`Error`] tied to the current argument.
    pub fn validate<T, S: ToString, F: FnOnce(&T) -> Option<S>>(
        &mut self,
        value: &T,
        callback: F,
    ) -> Result<(), Error> {
        match callback(value) {
            Some(reason) => Err(Error::invalid(self.arg, &reason.to_string())),
            None => Ok(()),
        }
    }

    /// Builds an "unexpected option" error for the current argument.
    #[must_use]
    pub fn unexpected(&self) -> Result<(), Error> {
        Err(if self.config_mode {
            Error::new(format!("unexpected option: {}", self.arg.value))
        } else {
            match self.arg.arg {
                Arg::Positional(_) => {
                    Error::new(format!("unexpected {}", self.arg.name()))
                }
                Arg::Flag(_) => {
                    Error::new(format!("unexpected flag: {}", self.arg.name()))
                }
            }
        })
    }
}

/// Whether a flag is short or long form.
#[derive(Eq, PartialEq, Clone, Copy)]
pub enum FlagType {
    /// Single-dash short flag like `-f`.
    Short,
    /// Double-dash long flag like `--foo`.
    Long,
}

/// A parsed argument, either a named flag or a positional value.
#[derive(Eq, PartialEq, Clone, Copy)]
pub enum Arg<'a> {
    /// Named flag.
    Flag(&'a str),
    /// Positional value.
    Positional(&'a str),
}

impl<'a> Arg<'a> {
    /// Returns the underlying string for the flag name or positional value.
    pub fn name(&self) -> &'a str {
        match self {
            Arg::Positional(value) => value,
            Arg::Flag(name) => name,
        }
    }
}

/// A parsed argument with diagnostic metadata.
#[derive(Clone, Copy)]
pub struct ArgDetails<'a> {
    /// Raw value as it appeared on the command line or in the config file.
    pub value: &'a str,
    /// Parsed argument form, flag or positional.
    pub arg: Arg<'a>,
    flag_type: FlagType,
    n: usize,
}

impl<'a> ArgDetails<'a> {
    fn flag(name: &'a str, flag_type: FlagType) -> ArgDetails<'a> {
        Self {
            value: name,
            arg: Arg::Flag(name),
            flag_type,
            n: 0,
        }
    }

    fn positional(value: &'a str, idx: usize) -> ArgDetails<'a> {
        Self {
            value,
            arg: Arg::Positional(value),
            flag_type: FlagType::Short,
            n: idx,
        }
    }
}

impl<'a> PartialEq<&str> for ArgDetails<'a> {
    fn eq(&self, other: &&str) -> bool {
        self.value == *other
    }
}

impl<'a> std::fmt::Display for ArgDetails<'a> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.name())
    }
}

impl<'a> ArgDetails<'a> {
    /// Returns a human-readable name like `--foo`, `-f`, or `2nd positional`.
    pub fn name(&self) -> String {
        match self.arg {
            Arg::Positional(_) => {
                format!("{}{} positional", self.n, ordinal_suffix(self.n as i32))
            }
            Arg::Flag(name) => match self.flag_type {
                FlagType::Short => format!("-{}", name),
                FlagType::Long => format!("--{}", name),
            },
        }
    }
}
