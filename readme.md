# option-parser

streaming cli/config option parser.

### cli example

```rust
use option_parser::{Arg, ArgParser, OptionParser};

let os_args: Vec<Vec<u8>> = std::env::args_os().map(|a| a.into_encoded_bytes()).collect();
let args: Vec<&[u8]> = os_args[1..].iter().map(Vec::as_slice).collect();
let mut parser = ArgParser::new(&args);

let mut name: Option<String> = None;
let mut count: u32 = 1;
let mut files: Vec<Vec<u8>> = Vec::new();

while let Some(arg) = parser.next_arg().parse()? {
    match arg {
        Arg::Flag(b"n") | Arg::Flag(b"name") => name = Some(parser.next_value()?.parse()?),
        Arg::Flag(b"c") | Arg::Flag(b"count") => count = parser.next_value()?.parse()?,
        Arg::Positional(value) => files.push(value.to_vec()),
        _ => parser.unexpected()?,
    }
}
```

handles `-n foo`, `--name foo`, `--name=foo`, `-n=foo`, combined short flags like `-vvc 3`, and positional arguments.

### values and args

a value belongs to the flag just parsed. an arg is the next item in argv.

`parser.next_value()?` takes the attached value or the next arg, `-c3` or `-c 3`.
`parser.next_optional_value()?` only takes an attached value, `--color=always` or
`-c3`, so `--color always` leaves `always` as a positional.

`parser.next_arg().raw()?` takes the next arg verbatim, never treated as a flag,
for everything after `--`:

```rust
Arg::Positional(b"--") => {
    while let Some(file) = parser.next_arg().raw()? {
        files.push(file.raw().to_vec());
    }
}
```

### str or bytes

the parsers are generic over their input form via `MaybeUtf8`, implemented for
exactly `str` and `[u8]`. cli input is `&[&str]` or `&[&[u8]]`, a config source
is `&str` or `&[u8]`, and every flag name and value keeps that form, str input
yields `&str` and `Arg::Flag("n")` patterns, byte input yields `&[u8]` and
`Arg::Flag(b"n")`. `.raw()` on a value gives it verbatim in the input form,
`.utf8()` gives a str, free on str, validated on bytes. `.parse()` layers
`FromStr` on top of `.utf8()`, so str input never pays utf-8 validation and a
decode error is reported against the flag that owns it.

### config example

```rust
use option_parser::{Arg, ConfigParser, OptionParser};

let source = std::fs::read_to_string("config")?;
let mut parser = ConfigParser::new(source.as_str());

while let Some(arg) = parser.next_arg().parse()? {
    // same match arms as CLI, str patterns
}
```

parsing is zero-copy, every flag name and value is a slice of the source.

config file syntax:

```
# one option per line, leading -- is optional
name foo
count 3
verbose
path "some value with spaces"
motd 'multiline values
are typed literally'
```

quotes of either kind span verbatim until the matching quote, no escapes,
embed one quote kind inside the other. a boolean flag is a bare word on a
line. `=` is cli-only.

### shared handler

`OptionParser` is the trait both parsers implement, so one handler drives the
cli and the config file with the same match arms:

```rust
use option_parser::{Arg, ArgParser, ConfigParser, Error, OptionParser};

fn handle<'a>(parser: &mut impl OptionParser<'a, str>) -> Result<(), Error> {
    while let Some(arg) = parser.next_arg().parse()? {
        match arg {
            Arg::Flag("help") => {
                parser.cli_only()?;    // errors if used in config
                print_help();
            }
            Arg::Flag("theme") => {
                parser.config_only()?; // errors if used on CLI
                theme = parser.next_value()?.parse()?;
            }
            _ => parser.unexpected()?,
        }
    }
    Ok(())
}

handle(&mut ArgParser::new(&args))?;
handle(&mut ConfigParser::new(source.as_str()))?;
```

### validation

```rust
let port: u16 = parser.next_value()?.parse()?;
parser.validate(&port, |p| (*p < 1024).then_some("must be >= 1024"))?;
```
