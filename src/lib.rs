//! Command-line and config-file option parser.

use std::marker::PhantomData;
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

mod sealed {
    use super::{Arg, Error, Value};

    pub trait Parser<'a, S: ?Sized> {
        fn parse_arg(&mut self) -> Result<Option<Arg<'a, S>>, Error>;
        fn next_raw_arg(&mut self) -> Result<Option<Value<'a, S>>, Error>;
        fn flag_value(&mut self, take_next_arg: bool) -> Result<Option<&'a S>, Error>;
    }
}

/// Streaming option consumer surface, implemented by [`ArgParser`] and [`ConfigParser`].
pub trait OptionParser<'a, S: MaybeUtf8 + ?Sized>: sealed::Parser<'a, S> {
    /// Returns the next argument, consumed by parsing it into an [`Arg`] or taking it verbatim.
    fn next_arg(&mut self) -> NextArg<'_, 'a, S, Self> {
        NextArg {
            parser: self,
            marker: PhantomData,
        }
    }

    /// Consumes the value for the current flag, attached or the next argument, erroring when no value is provided.
    fn next_value(&mut self) -> Result<Value<'a, S>, Error> {
        match self.flag_value(true)? {
            Some(value) => Ok(Value {
                value,
                arg: self.arg(),
            }),
            None => Err(Error::invalid(self.arg(), "no value provided")),
        }
    }

    /// Consumes the value attached to the current flag, returning [`None`] if absent.
    fn next_optional_value(&mut self) -> Result<Option<Value<'a, S>>, Error> {
        match self.flag_value(false)? {
            Some(value) => Ok(Some(Value {
                value,
                arg: self.arg(),
            })),
            None => Ok(None),
        }
    }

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

/// A value consumed from the input, tied to its argument for error messages.
#[derive(Debug)]
pub struct Value<'a, S: ?Sized> {
    value: &'a S,
    arg: ArgDetails<'a, S>,
}

impl<'a, S: MaybeUtf8 + ?Sized> Value<'a, S> {
    /// Returns the value verbatim.
    pub fn raw(self) -> &'a S {
        self.value
    }

    /// Parses the value via [`FromStr`].
    pub fn parse<T: FromStr>(self) -> Result<T, Error>
    where
        <T as FromStr>::Err: std::error::Error + Send + Sync + 'static,
    {
        let value = self
            .value
            .utf8()
            .map_err(|e| Error::invalid(self.arg, &e.to_string()))?;
        T::from_str(value).map_err(|e| Error::invalid(self.arg, &e.to_string()))
    }
}

/// The next argument, consumed by parsing it into an [`Arg`] or taking it verbatim.
#[must_use]
pub struct NextArg<'p, 'a, S: ?Sized, P: ?Sized> {
    parser: &'p mut P,
    marker: PhantomData<&'a S>,
}

impl<'p, 'a, S: MaybeUtf8 + ?Sized, P: OptionParser<'a, S> + ?Sized> NextArg<'p, 'a, S, P> {
    /// Parses the argument into a flag or positional, returning [`None`] at end of input.
    pub fn parse(self) -> Result<Option<Arg<'a, S>>, Error> {
        self.parser.parse_arg()
    }

    /// Consumes the argument verbatim as a positional, returning [`None`] at end of input.
    pub fn raw(self) -> Result<Option<Value<'a, S>>, Error> {
        self.parser.next_raw_arg()
    }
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
        parser.advance();
        parser
    }

    fn advance(&mut self) {
        self.long_flag_value = None;
        self.short_flag_idx = None;
        self.raw_arg = self.raw_args.next().copied();
    }

    fn unexpected_value(&self) -> Error {
        Error::new(format!("unexpected value for {}", self.arg.name()))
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
            self.advance();
            self.arg = ArgDetails::flag(arg.slice(name_start, bytes.len()), flag_type);
        }
        Ok(Some(self.arg.arg))
    }
}

impl<'a, S: MaybeUtf8 + ?Sized> sealed::Parser<'a, S> for ArgParser<'a, S> {
    fn parse_arg(&mut self) -> Result<Option<Arg<'a, S>>, Error> {
        if let Some(short_flag_idx) = self.short_flag_idx {
            let arg = self.raw_arg.unwrap();
            let bytes = arg.bytes();
            if short_flag_idx < bytes.len() {
                if !bytes[short_flag_idx].is_ascii_alphabetic() {
                    return Err(self.unexpected_value());
                }
                let name = arg.slice(short_flag_idx, short_flag_idx + 1);
                self.short_flag_idx = Some(short_flag_idx + 1);
                self.arg = ArgDetails::flag(name, FlagType::Short);
                return Ok(Some(self.arg.arg));
            }
            self.advance();
        }
        if self.long_flag_value.is_some() {
            return Err(self.unexpected_value());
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
                self.advance();
                self.positional_idx += 1;
                self.arg = ArgDetails::positional(arg, self.positional_idx);
                Ok(Some(self.arg.arg))
            }
        }
    }

    fn next_raw_arg(&mut self) -> Result<Option<Value<'a, S>>, Error> {
        if let Some(short_flag_idx) = self.short_flag_idx {
            if short_flag_idx < self.raw_arg.unwrap().bytes().len() {
                return Err(self.unexpected_value());
            }
            self.advance();
        }
        if self.long_flag_value.is_some() {
            return Err(self.unexpected_value());
        }
        let Some(arg) = self.raw_arg else {
            return Ok(None);
        };
        self.advance();
        self.positional_idx += 1;
        self.arg = ArgDetails::positional(arg, self.positional_idx);
        Ok(Some(Value {
            value: arg,
            arg: self.arg,
        }))
    }

    fn flag_value(&mut self, take_next_arg: bool) -> Result<Option<&'a S>, Error> {
        if let Arg::Positional(_) = self.arg.arg {
            return Ok(None);
        }
        self.arg.n += 1;
        if let Some(value) = self.long_flag_value {
            self.advance();
            return Ok(Some(value));
        }
        if let Some(short_flag_idx) = self.short_flag_idx {
            let arg = self.raw_arg.unwrap();
            let bytes = arg.bytes();
            if short_flag_idx < bytes.len() {
                if bytes[short_flag_idx] == b'=' {
                    self.advance();
                    return Ok(Some(arg.slice(short_flag_idx + 1, bytes.len())));
                }
                for i in short_flag_idx + 1..bytes.len() {
                    if bytes[i].is_ascii_alphabetic() {
                        self.short_flag_idx = Some(i);
                        return Ok(Some(arg.slice(short_flag_idx, i)));
                    }
                }
                self.advance();
                return Ok(Some(arg.slice(short_flag_idx, bytes.len())));
            }
            self.advance();
        }
        if !take_next_arg {
            return Ok(None);
        }
        let Some(arg) = self.raw_arg else {
            return Ok(None);
        };
        self.advance();
        Ok(Some(arg))
    }
}

impl<'a, S: MaybeUtf8 + ?Sized> OptionParser<'a, S> for ArgParser<'a, S> {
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
    positional_idx: usize,
    arg: ArgDetails<'a, S>,
}

impl<'a, S: MaybeUtf8 + ?Sized> ConfigParser<'a, S> {
    /// Returns a parser over raw config-file source.
    pub fn new(source: &'a S) -> Self {
        Self {
            source,
            pos: 0,
            line_start: true,
            positional_idx: 0,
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

    fn skip_blank(&mut self) -> Option<u8> {
        loop {
            match self.peek()? {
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
                b => return Some(b),
            }
        }
    }
}

impl<'a, S: MaybeUtf8 + ?Sized> sealed::Parser<'a, S> for ConfigParser<'a, S> {
    fn parse_arg(&mut self) -> Result<Option<Arg<'a, S>>, Error> {
        let Some(b) = self.skip_blank() else {
            return Ok(None);
        };
        if self.line_start {
            let token = self.lex_token(b)?;
            let bytes = token.bytes();
            let dashes = bytes.iter().take(2).take_while(|&&b| b == b'-').count();
            let name = token.slice(dashes, bytes.len());
            self.arg = ArgDetails::flag(name, FlagType::Long);
            return Ok(Some(self.arg.arg));
        }
        let token = self.lex_token(b)?;
        Err(Error::new(format!(
            "unexpected value for {}: {}",
            String::from_utf8_lossy(self.arg.value.bytes()),
            String::from_utf8_lossy(token.bytes())
        )))
    }

    fn next_raw_arg(&mut self) -> Result<Option<Value<'a, S>>, Error> {
        let Some(b) = self.skip_blank() else {
            return Ok(None);
        };
        let token = self.lex_token(b)?;
        self.positional_idx += 1;
        self.arg = ArgDetails::positional(token, self.positional_idx);
        Ok(Some(Value {
            value: token,
            arg: self.arg,
        }))
    }

    fn flag_value(&mut self, _: bool) -> Result<Option<&'a S>, Error> {
        if let Arg::Positional(_) = self.arg.arg {
            return Ok(None);
        }
        self.arg.n += 1;
        match self.peek() {
            None | Some(b'#') | Some(b'\n') | Some(b'\r') => Ok(None),
            Some(b) => Ok(Some(self.lex_token(b)?)),
        }
    }
}

impl<'a, S: MaybeUtf8 + ?Sized> OptionParser<'a, S> for ConfigParser<'a, S> {
    fn arg(&self) -> ArgDetails<'a, S> {
        self.arg
    }

    fn is_config(&self) -> bool {
        true
    }
}

/// Whether a flag is short or long form.
#[derive(Debug, Eq, PartialEq, Clone, Copy)]
pub enum FlagType {
    /// Single-dash short flag like `-f`.
    Short,
    /// Double-dash long flag like `--foo`.
    Long,
}

/// A parsed argument, either a named flag or a positional value.
#[derive(Debug)]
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
#[derive(Debug)]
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
