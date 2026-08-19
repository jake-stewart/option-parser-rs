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
    fn invalid<S: MaybeUtf8 + ?Sized>(arg: ArgDetails<S>, reason: &str) -> Self {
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

/// Parser input, utf8 or not utf8 encoded.
pub trait MaybeUtf8: 'static {
    /// Returns the underlying bytes.
    fn bytes(&self) -> &[u8];
    /// Returns the value as utf8, str verbatim, bytes validated.
    fn utf8(&self) -> Result<&str, std::str::Utf8Error>;
    /// Returns the subrange, which must fall on character boundaries.
    fn slice(&self, start: usize, end: usize) -> &Self;
    /// Returns the empty value.
    fn empty() -> &'static Self;
}

impl MaybeUtf8 for str {
    fn bytes(&self) -> &[u8] {
        self.as_bytes()
    }

    fn utf8(&self) -> Result<&str, std::str::Utf8Error> {
        Ok(self)
    }

    fn slice(&self, start: usize, end: usize) -> &str {
        &self[start..end]
    }

    fn empty() -> &'static str {
        ""
    }
}

impl MaybeUtf8 for [u8] {
    fn bytes(&self) -> &[u8] {
        self
    }

    fn utf8(&self) -> Result<&str, std::str::Utf8Error> {
        std::str::from_utf8(self)
    }

    fn slice(&self, start: usize, end: usize) -> &[u8] {
        &self[start..end]
    }

    fn empty() -> &'static [u8] {
        b""
    }
}

/// Streaming parser for command-line flags, positional arguments, and config-file tokens.
pub struct OptionParser<'a, S: ?Sized> {
    raw_args: std::slice::Iter<'a, &'a S>,
    raw_arg: Option<&'a S>,
    short_flag_idx: Option<usize>,
    long_flag_value: Option<&'a S>,
    positional_idx: usize,
    arg: ArgDetails<'a, S>,
    config_mode: bool,
}

impl<'a, S: MaybeUtf8 + ?Sized> OptionParser<'a, S> {
    fn new(args: &'a [&'a S], config_mode: bool) -> Self {
        let mut parser = Self {
            raw_args: args.iter(),
            raw_arg: None,
            short_flag_idx: None,
            long_flag_value: None,
            positional_idx: 0,
            arg: ArgDetails {
                value: S::empty(),
                n: 0,
                arg: Arg::Positional(S::empty()),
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
        self.raw_arg = self.raw_args.next().copied();
    }

    fn parse_named_flag(
        &mut self,
        arg: &'a S,
        name_start: usize,
        flag_type: FlagType,
    ) -> Result<Option<Arg<'a, S>>, Error> {
        let bytes = arg.bytes();
        if let Some(idx) = bytes.iter().position(|&b| b == b'=') {
            let key = arg.slice(name_start, idx);
            self.arg = ArgDetails::flag(key, flag_type);
            self.long_flag_value = Some(arg.slice(idx + 1, bytes.len()));
        } else {
            self.next_arg();
            self.arg = ArgDetails::flag(arg.slice(name_start, bytes.len()), flag_type);
        }
        Ok(Some(self.arg.arg))
    }

    fn typed_value<T: FromStr>(&self, value: &'a S) -> Result<T, Error>
    where
        <T as FromStr>::Err: std::error::Error + Send + Sync + 'static,
    {
        let value = value
            .utf8()
            .map_err(|e| Error::invalid(self.arg, &e.to_string()))?;
        T::from_str(value).map_err(|e| Error::invalid(self.arg, &e.to_string()))
    }
}

impl<'a, S: MaybeUtf8 + ?Sized> OptionParser<'a, S> {
    /// Returns a parser over CLI-style arguments.
    pub fn args(args: &'a [&'a S]) -> Self {
        Self::new(args, false)
    }

    /// Returns a parser over config-file tokens.
    pub fn config(args: &'a [&'a S]) -> Self {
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
                String::from_utf8_lossy(self.arg.value.bytes())
            )))
        } else {
            Ok(())
        }
    }

    /// Advances to the next flag or positional argument, returning [`None`] at end of input.
    pub fn parse_arg(&mut self) -> Result<Option<Arg<'a, S>>, Error> {
        if let Some(short_flag_idx) = self.short_flag_idx {
            let arg = self.raw_arg.unwrap();
            let bytes = arg.bytes();
            if short_flag_idx < bytes.len() {
                if bytes[short_flag_idx].is_ascii_alphabetic() {
                    let name = arg.slice(short_flag_idx, short_flag_idx + 1);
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
                let bytes = arg.bytes();
                if bytes.starts_with(b"--") && bytes.len() > 2 {
                    return self.parse_named_flag(arg, 2, FlagType::Long);
                } else if bytes.first() == Some(&b'-')
                    && bytes.get(1).is_some_and(|b| b.is_ascii_alphabetic())
                {
                    let name = arg.slice(1, 2);
                    self.short_flag_idx = Some(2);
                    self.arg = ArgDetails::flag(name, FlagType::Short);
                    return Ok(Some(self.arg.arg));
                }
                if self.config_mode {
                    return Err(Error::new(format!(
                        "unexpected value for {}: {}",
                        String::from_utf8_lossy(self.arg.value.bytes()),
                        String::from_utf8_lossy(bytes)
                    )));
                }
                self.next_arg();
                self.positional_idx += 1;
                self.arg = ArgDetails::positional(arg, self.positional_idx);
                Ok(Some(self.arg.arg))
            }
        }
    }

    /// Consumes the next value for the current argument verbatim, returning [`None`] if absent.
    pub fn optional_raw(&mut self) -> Result<Option<&'a S>, Error> {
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
                return Ok(Some(value));
            }
        }
        if let Some(short_flag_idx) = self.short_flag_idx {
            let arg = self.raw_arg.unwrap();
            let bytes = arg.bytes();
            if short_flag_idx < bytes.len() {
                for i in short_flag_idx + 1..bytes.len() {
                    if bytes[i].is_ascii_alphabetic() {
                        self.short_flag_idx = Some(i);
                        return Ok(Some(arg.slice(short_flag_idx, i)));
                    }
                }
                self.next_arg();
                return Ok(Some(arg.slice(short_flag_idx, bytes.len())));
            }
            self.next_arg();
        }
        if self.raw_arg.is_none() {
            self.next_arg();
        }
        if let Some(arg) = self.raw_arg {
            self.next_arg();
            return Ok(Some(arg));
        }
        Ok(None)
    }

    /// Like [`OptionParser::optional_raw`] but errors when no value is available.
    pub fn raw(&mut self) -> Result<&'a S, Error> {
        match self.optional_raw()? {
            Some(value) => Ok(value),
            None => Err(Error::invalid(self.arg, "no value provided")),
        }
    }

    /// Consumes the next value for the current argument and parses it via [`FromStr`], returning [`None`] if absent.
    pub fn optional_value<T: FromStr>(&mut self) -> Result<Option<T>, Error>
    where
        <T as FromStr>::Err: std::error::Error + Send + Sync + 'static,
    {
        match self.optional_raw()? {
            None => Ok(None),
            Some(value) => Ok(Some(self.typed_value(value)?)),
        }
    }

    /// Like [`OptionParser::optional_value`] but errors when no value is available.
    pub fn parse_value<T: FromStr>(&mut self) -> Result<T, Error>
    where
        <T as FromStr>::Err: std::error::Error + Send + Sync + 'static,
    {
        let value = self.raw()?;
        self.typed_value(value)
    }

    /// Runs `callback` against `value` and converts a returned reason into an [`Error`] tied to the current argument.
    pub fn validate<T, R: ToString, F: FnOnce(&T) -> Option<R>>(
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
            Error::new(format!(
                "unexpected option: {}",
                String::from_utf8_lossy(self.arg.value.bytes())
            ))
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
pub enum Arg<'a, S: ?Sized> {
    /// Named flag.
    Flag(&'a S),
    /// Positional value.
    Positional(&'a S),
}

impl<'a, S: ?Sized> Clone for Arg<'a, S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<'a, S: ?Sized> Copy for Arg<'a, S> {}

impl<'a, S: ?Sized + PartialEq> PartialEq for Arg<'a, S> {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Arg::Flag(a), Arg::Flag(b)) => a == b,
            (Arg::Positional(a), Arg::Positional(b)) => a == b,
            _ => false,
        }
    }
}

impl<'a, S: ?Sized + Eq> Eq for Arg<'a, S> {}

impl<'a, S: ?Sized> Arg<'a, S> {
    /// Returns the underlying value for the flag name or positional.
    pub fn name(&self) -> &'a S {
        match self {
            Arg::Positional(value) => value,
            Arg::Flag(name) => name,
        }
    }
}

/// A parsed argument with diagnostic metadata.
pub struct ArgDetails<'a, S: ?Sized> {
    /// Raw value as it appeared on the command line or in the config file.
    pub value: &'a S,
    /// Parsed argument form, flag or positional.
    pub arg: Arg<'a, S>,
    flag_type: FlagType,
    n: usize,
}

impl<'a, S: ?Sized> Clone for ArgDetails<'a, S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<'a, S: ?Sized> Copy for ArgDetails<'a, S> {}

impl<'a, S: ?Sized> ArgDetails<'a, S> {
    fn flag(name: &'a S, flag_type: FlagType) -> ArgDetails<'a, S> {
        Self {
            value: name,
            arg: Arg::Flag(name),
            flag_type,
            n: 0,
        }
    }

    fn positional(value: &'a S, idx: usize) -> ArgDetails<'a, S> {
        Self {
            value,
            arg: Arg::Positional(value),
            flag_type: FlagType::Short,
            n: idx,
        }
    }
}

impl<'a, S: MaybeUtf8 + ?Sized> PartialEq<&str> for ArgDetails<'a, S> {
    fn eq(&self, other: &&str) -> bool {
        self.value.bytes() == other.as_bytes()
    }
}

impl<'a, S: MaybeUtf8 + ?Sized> std::fmt::Display for ArgDetails<'a, S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.name())
    }
}

impl<'a, S: MaybeUtf8 + ?Sized> ArgDetails<'a, S> {
    /// Returns a human-readable name like `--foo`, `-f`, or `2nd positional`.
    pub fn name(&self) -> String {
        match self.arg {
            Arg::Positional(_) => {
                format!("{}{} positional", self.n, ordinal_suffix(self.n as i32))
            }
            Arg::Flag(name) => match self.flag_type {
                FlagType::Short => format!("-{}", String::from_utf8_lossy(name.bytes())),
                FlagType::Long => format!("--{}", String::from_utf8_lossy(name.bytes())),
            },
        }
    }
}
