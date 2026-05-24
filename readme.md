# option-parser

streaming cli/config option parser.

### cli example

```rust
use option_parser::{Arg, OptionParser, read_os_args};

let args = read_os_args();
let mut parser = OptionParser::args(&args[1..]);

let mut name: Option<String> = None;
let mut count: u32 = 1;
let mut files: Vec<String> = Vec::new();

while let Some(arg) = parser.parse_arg()? {
    match arg {
        Arg::Flag("n") | Arg::Flag("name") => name = Some(parser.parse_value()?),
        Arg::Flag("c") | Arg::Flag("count") => count = parser.parse_value()?,
        Arg::Positional(value) => files.push(value.to_string()),
        _ => parser.unexpected()?,
    }
}
```

handles `-n foo`, `--name foo`, `--name=foo`, `-n=foo`, combined short flags like `-vvc 3`, and positional arguments.

### config example

```rust
use option_parser::{OptionParser, read_config_file};

let tokens = read_config_file("config")?;
let mut parser = OptionParser::config(&tokens);

while let Some(arg) = parser.parse_arg()? {
    // same match arms as CLI
}
```

config file syntax:

```
# one option per line, leading -- is implied
name foo
count 3
path "some value with spaces"
```

### validation

```rust
let port: u16 = parser.parse_value()?;
parser.validate(&port, |p| (*p < 1024).then_some("must be >= 1024"))?;
```

### cli-only / config-only options

```rust
Arg::Flag("help") => {
    parser.cli_only()?;       // errors if used in config
    print_help();
}
Arg::Flag("theme") => {
    parser.config_only()?;    // errors if used on CLI
    theme = parser.parse_value()?;
}
```
