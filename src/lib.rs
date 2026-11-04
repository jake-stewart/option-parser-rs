//! Command-line and config-file option parser.

use std::str::FromStr;

fn ordinal_suffix(n: i32) -> &'static str {
    match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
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

/// Streaming option consumer surface, implemented by [`ArgParser`] and [`ConfigParser`].
pub trait OptionParser<'a, S: MaybeUtf8 + ?Sized> {
    /// Advances to the next flag or positional argument, returning [`None`] at end of input.
    fn parse_arg(&mut self) -> Result<Option<Arg<'a, S>>, Error>;

    /// Consumes the next value for the current argument verbatim, returning [`None`] if absent.
    fn optional_raw(&mut self) -> Result<Option<&'a S>, Error>;

    /// Returns details for the current argument.
    fn arg(&self) -> ArgDetails<'a, S>;

    /// Returns whether this parser reads a config file.
    fn is_config(&self) -> bool;

    /// Errors if the current option was supplied via a config file.
    fn cli_only(&self) -> Result<(), Error> {
        if self.is_config() {
            Err(Error::new(format!(
                "{} cannot be used as a config option",
                self.arg().name()
            )))
        } else {
            Ok(())
        }
    }

    /// Errors if the current option was supplied on the CLI.
    fn config_only(&self) -> Result<(), Error> {
        if !self.is_config() {
            Err(Error::new(format!(
                "{} cannot be used as a cli option",
                String::from_utf8_lossy(self.arg().value.bytes())
            )))
        } else {
            Ok(())
        }
    }

    /// Like [`OptionParser::optional_raw`] but errors when no value is available.
    fn raw(&mut self) -> Result<&'a S, Error> {
        match self.optional_raw()? {
            Some(value) => Ok(value),
            None => Err(Error::invalid(self.arg(), "no value provided")),
        }
    }

    /// Consumes the next value for the current argument and parses it via [`FromStr`], returning [`None`] if absent.
    fn optional_value<T: FromStr>(&mut self) -> Result<Option<T>, Error>
    where
        <T as FromStr>::Err: std::error::Error + Send + Sync + 'static,
    {
        match self.optional_raw()? {
            None => Ok(None),
            Some(value) => Ok(Some(typed_value(self.arg(), value)?)),
        }
    }

    /// Like [`OptionParser::optional_value`] but errors when no value is available.
    fn parse_value<T: FromStr>(&mut self) -> Result<T, Error>
    where
        <T as FromStr>::Err: std::error::Error + Send + Sync + 'static,
    {
        let value = self.raw()?;
        typed_value(self.arg(), value)
    }

    /// Runs `callback` against `value` and converts a returned reason into an [`Error`] tied to the current argument.
    fn validate<T, R: ToString, F: FnOnce(&T) -> Option<R>>(
        &mut self,
        value: &T,
        callback: F,
    ) -> Result<(), Error> {
        match callback(value) {
            Some(reason) => Err(Error::invalid(self.arg(), &reason.to_string())),
            None => Ok(()),
        }
    }

    /// Builds an "unexpected option" error for the current argument.
    #[must_use]
    fn unexpected(&self) -> Result<(), Error> {
        let arg = self.arg();
        Err(if self.is_config() {
            Error::new(format!(
                "unexpected option: {}",
                String::from_utf8_lossy(arg.value.bytes())
            ))
        } else {
            match arg.arg {
                Arg::Positional(_) => Error::new(format!("unexpected {}", arg.name())),
                Arg::Flag(_) => Error::new(format!("unexpected flag: {}", arg.name())),
            }
        })
    }
}

fn typed_value<'a, T: FromStr, S: MaybeUtf8 + ?Sized>(
    arg: ArgDetails<'a, S>,
    value: &'a S,
) -> Result<T, Error>
where
    <T as FromStr>::Err: std::error::Error + Send + Sync + 'static,
{
    let value = value
        .utf8()
        .map_err(|e| Error::invalid(arg, &e.to_string()))?;
    T::from_str(value).map_err(|e| Error::invalid(arg, &e.to_string()))
}

/// Streaming parser for command-line flags and positional arguments.
pub struct ArgParser<'a, S: ?Sized> {
    raw_args: std::slice::Iter<'a, &'a S>,
    raw_arg: Option<&'a S>,
    short_flag_idx: Option<usize>,
    long_flag_value: Option<&'a S>,
    positional_idx: usize,
    arg: ArgDetails<'a, S>,
}

impl<'a, S: MaybeUtf8 + ?Sized> ArgParser<'a, S> {
    /// Returns a parser over CLI-style arguments.
    pub fn new(args: &'a [&'a S]) -> Self {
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

    fn next_value(&mut self, take_next_arg: bool) -> Result<Option<&'a S>, Error> {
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
                if bytes[short_flag_idx] == b'=' {
                    self.next_arg();
                    return Ok(Some(arg.slice(short_flag_idx + 1, bytes.len())));
                }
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
        if !take_next_arg {
            return Ok(None);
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
}

impl<'a, S: MaybeUtf8 + ?Sized> OptionParser<'a, S> for ArgParser<'a, S> {
    fn parse_arg(&mut self) -> Result<Option<Arg<'a, S>>, Error> {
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
                self.next_arg();
                self.positional_idx += 1;
                self.arg = ArgDetails::positional(arg, self.positional_idx);
                Ok(Some(self.arg.arg))
            }
        }
    }

    fn optional_raw(&mut self) -> Result<Option<&'a S>, Error> {
        let take_next_arg = matches!(self.arg.arg, Arg::Positional(_));
        self.next_value(take_next_arg)
    }

    fn raw(&mut self) -> Result<&'a S, Error> {
        match self.next_value(true)? {
            Some(value) => Ok(value),
            None => Err(Error::invalid(self.arg, "no value provided")),
        }
    }

    fn arg(&self) -> ArgDetails<'a, S> {
        self.arg
    }

    fn is_config(&self) -> bool {
        false
    }
}

/// Streaming parser over raw config-file source.
pub struct ConfigParser<'a, S: ?Sized> {
    source: &'a S,
    pos: usize,
    line_start: bool,
    arg: ArgDetails<'a, S>,
}

impl<'a, S: MaybeUtf8 + ?Sized> ConfigParser<'a, S> {
    /// Returns a parser over raw config-file source.
    pub fn new(source: &'a S) -> Self {
        Self {
            source,
            pos: 0,
            line_start: true,
            arg: ArgDetails {
                value: S::empty(),
                n: 0,
                arg: Arg::Positional(S::empty()),
                flag_type: FlagType::Short,
            },
        }
    }

    fn peek(&mut self) -> Option<u8> {
        let bytes = self.source.bytes();
        while let Some(&b) = bytes.get(self.pos) {
            if b == b' ' || b == b'\t' {
                self.pos += 1;
            } else {
                return Some(b);
            }
        }
        None
    }

    fn lex_token(&mut self, first: u8) -> Result<&'a S, Error> {
        let bytes = self.source.bytes();
        self.line_start = false;
        if first == b'"' || first == b'\'' {
            let start = self.pos + 1;
            for i in start..bytes.len() {
                if bytes[i] == first {
                    self.pos = i + 1;
                    return Ok(self.source.slice(start, i));
                }
            }
            Err(Error::new("unclosed quote".to_string()))
        } else {
            let start = self.pos;
            let mut i = start;
            while i < bytes.len() && !matches!(bytes[i], b' ' | b'\t' | b'\n' | b'\r' | b'#') {
                i += 1;
            }
            self.pos = i;
            Ok(self.source.slice(start, i))
        }
    }
}

impl<'a, S: MaybeUtf8 + ?Sized> OptionParser<'a, S> for ConfigParser<'a, S> {
    fn parse_arg(&mut self) -> Result<Option<Arg<'a, S>>, Error> {
        loop {
            let Some(b) = self.peek() else {
                return Ok(None);
            };
            match b {
                b'#' => {
                    let bytes = self.source.bytes();
                    while self.pos < bytes.len() && bytes[self.pos] != b'\n' {
                        self.pos += 1;
                    }
                }
                b'\n' | b'\r' => {
                    self.pos += 1;
                    self.line_start = true;
                }
                _ => {
                    if self.line_start {
                        let token = self.lex_token(b)?;
                        let bytes = token.bytes();
                        let dashes = bytes.iter().take(2).take_while(|&&b| b == b'-').count();
                        let name = token.slice(dashes, bytes.len());
                        self.arg = ArgDetails::flag(name, FlagType::Long);
                        return Ok(Some(self.arg.arg));
                    }
                    let token = self.lex_token(b)?;
                    return Err(Error::new(format!(
                        "unexpected value for {}: {}",
                        String::from_utf8_lossy(self.arg.value.bytes()),
                        String::from_utf8_lossy(token.bytes())
                    )));
                }
            }
        }
    }

    fn optional_raw(&mut self) -> Result<Option<&'a S>, Error> {
        self.arg.n += 1;
        match self.peek() {
            None | Some(b'#') | Some(b'\n') | Some(b'\r') => Ok(None),
            Some(b) => Ok(Some(self.lex_token(b)?)),
        }
    }

    fn arg(&self) -> ArgDetails<'a, S> {
        self.arg
    }

    fn is_config(&self) -> bool {
        true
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
