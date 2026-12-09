mod debug_settings;
mod output;
mod worker;

use clap::{Parser, Subcommand, ValueEnum};
use fusorlint_core::config::{load_config, RuleSetting};
use fusorlint_core::discover::unreadable_ignore_file;
use fusorlint_core::{redact, rules, shown_path, Severity};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// Unofficial porting linter for projects that move to Quant Fusion.
///
/// Scans TypeScript, JavaScript, Solidity, foundry.toml and Hardhat
/// configuration files, and reports what relies on something that Quant's
/// documentation for Fusion does not list.
///
/// Exit codes: 0 nothing above the allowed severity, 1 findings above it,
/// 2 the tool could not run.
#[derive(Parser)]
#[command(name = "fusorlint", version)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,

    /// Files or folders to scan [default: the current folder]. The
    /// fusorlint.toml of the first PATH applies to all of them.
    #[arg(value_name = "PATH")]
    paths: Vec<PathBuf>,

    /// Output format
    #[arg(long, value_enum, default_value_t = Format::Text)]
    format: Format,

    /// The highest severity that still exits 0
    #[arg(long, value_enum, value_name = "SEVERITY", default_value_t = Allowed::Warning)]
    max_severity_ok: Allowed,

    /// Switch a rule on, at its default severity (repeatable)
    #[arg(long = "rule", value_name = "ID")]
    rule: Vec<String>,

    /// Switch a rule off (repeatable; wins over --rule)
    #[arg(long = "no-rule", value_name = "ID")]
    no_rule: Vec<String>,

    /// Configuration file [default: fusorlint.toml in the first PATH]
    #[arg(long, value_name = "FILE")]
    config: Option<PathBuf>,

    /// Also scan test code (test folders, *.test.*, *.spec.*, *.t.sol)
    #[arg(long)]
    include_tests: bool,
}

#[derive(Subcommand)]
enum Command {
    /// List every rule with its severity and source
    Rules,
    /// Print the long text of one rule
    Explain {
        /// A rule ID, as `fusorlint rules` lists them
        id: String,
    },
    /// Scan the files another fusorlint process sends, one at a time
    #[command(name = worker::SUBCOMMAND, hide = true)]
    ScanWorker,
}

#[derive(Clone, Copy, ValueEnum)]
enum Format {
    Text,
    Json,
    Sarif,
}

#[derive(Clone, Copy, ValueEnum)]
enum Allowed {
    Info,
    Warning,
}

const USAGE_ERROR: u8 = 2;
const FINDINGS: u8 = 1;

fn main() -> ExitCode {
    // A panic's message may quote a scanned file: print none of it. A parser
    // that panics on one file is caught by the scan and reported as a
    // `parse-error` finding of that file. This holds in the worker too.
    std::panic::set_hook(Box::new(|_| {}));
    match std::panic::catch_unwind(run) {
        Ok(code) => ExitCode::from(code),
        Err(_) => {
            eprintln!("fusorlint: internal error");
            ExitCode::from(USAGE_ERROR)
        }
    }
}

/// Prints `message` on standard error, after the tool's name, with its
/// control characters escaped: it may quote a path or a configuration file.
fn fail(message: &str) -> u8 {
    eprintln!("fusorlint: {}", output::printable(message));
    USAGE_ERROR
}

/// Clap's message for arguments it refused, safe to show. Clap quotes the
/// arguments, which may hold a key or control characters, so the message is
/// rendered again from the arguments, each redacted before its control
/// characters are escaped (an escape would end a key that a control
/// character splits), then redacted again. Should those arguments parse
/// (the change altered their meaning), each line of the first message is
/// redacted and escaped instead.
fn clap_message(first: &clap::Error) -> String {
    let shown: Vec<String> = std::env::args_os()
        .map(|a| output::printable(&redact(&a.to_string_lossy())))
        .collect();
    let text = match Cli::try_parse_from(shown) {
        Err(again) if again.kind() == first.kind() => again.render().to_string(),
        _ => first
            .render()
            .to_string()
            .lines()
            .map(|l| output::printable(&redact(l)) + "\n")
            .collect(),
    };
    redact(&text)
}

fn run() -> u8 {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(e) => {
            let text = clap_message(&e);
            if e.use_stderr() {
                eprint!("{text}");
            } else {
                print!("{text}");
            }
            return u8::try_from(e.exit_code()).unwrap_or(USAGE_ERROR);
        }
    };
    let mut stdout = std::io::stdout().lock();
    // Write errors (a closed pipe) are ignored: the exit code still says
    // what was found.
    match cli.command {
        Some(Command::Rules) => {
            let _ = output::rules_list(&mut stdout);
            0
        }
        Some(Command::Explain { ref id }) => match rules().iter().find(|r| r.id == id) {
            Some(r) => {
                let _ = output::explain(&mut stdout, r);
                0
            }
            // The ID is not echoed: it is the user's text.
            None => fail("that is not one of this tool's rule IDs; `fusorlint rules` lists them"),
        },
        Some(Command::ScanWorker) => {
            drop(stdout);
            worker::serve()
        }
        None => {
            drop(stdout);
            lint(cli)
        }
    }
}

fn lint(cli: Cli) -> u8 {
    let roots = if cli.paths.is_empty() {
        vec![PathBuf::from(".")]
    } else {
        cli.paths
    };
    for root in &roots {
        match std::fs::metadata(root) {
            Err(_) => {
                return fail(&format!(
                    "{}: no such file or folder, or it cannot be read",
                    shown_path(root)
                ))
            }
            // A folder given to scan must be listed; one below it that
            // cannot be gives a finding instead.
            Ok(m) if m.is_dir() && std::fs::read_dir(root).is_err() => {
                return fail(&format!(
                    "{}: this folder cannot be listed",
                    shown_path(root)
                ))
            }
            // Its ignore file would be opened by the walk: a named pipe
            // would make it wait, a device would never end.
            Ok(m) if m.is_dir() => {
                if let Some(name) = unreadable_ignore_file(root) {
                    return fail(&format!(
                        "{}: its {name} is not a regular file of at most 1 MiB",
                        shown_path(root)
                    ));
                }
            }
            Ok(_) => {}
        }
    }
    let first = &roots[0];
    let config_root = if first.is_dir() {
        first.as_path()
    } else {
        first.parent().unwrap_or(Path::new("."))
    };
    let mut config = match load_config(config_root, cli.config.as_deref()) {
        Ok(c) => c,
        Err(e) => return fail(&e.to_string()),
    };
    config.include_tests |= cli.include_tests;
    for (flag, ids) in [("--rule", &cli.rule), ("--no-rule", &cli.no_rule)] {
        if ids.iter().any(|id| !rules().iter().any(|r| r.id == id)) {
            return fail(&format!(
                "{flag} names a rule that is not one of this tool's; `fusorlint rules` lists them"
            ));
        }
    }
    for id in &cli.rule {
        let meta = rules().iter().find(|r| r.id == id).expect("checked above");
        let on = match meta.default {
            Severity::Info => RuleSetting::Info,
            Severity::Warning => RuleSetting::Warning,
            Severity::Error => RuleSetting::Error,
        };
        let setting = config.rules.entry(id.clone()).or_insert(RuleSetting::Off);
        if *setting == RuleSetting::Off {
            *setting = on;
        }
    }
    for id in &cli.no_rule {
        config.rules.insert(id.clone(), RuleSetting::Off);
    }

    // The scan runs in worker processes; the findings are printed here.
    let scanned = match worker::scan(&roots, &config) {
        Ok(scanned) => scanned,
        Err(e) => {
            let program = e
                .program
                .map_or_else(|| "fusorlint".to_string(), |p| shown_path(&p));
            return fail(&format!(
                "could not start its scanning process ({program}), so it shows no findings"
            ));
        }
    };
    // A lint that looked at nothing must not pass.
    if scanned.files == 0 {
        return fail("no file to scan under the given paths");
    }
    let findings = scanned.findings;

    let written = match cli.format {
        Format::Text => {
            // Colour only on a terminal, and never with NO_COLOR set.
            let mut out = anstream::stdout().lock();
            output::text(&mut out, &findings, scanned.files).and_then(|()| out.flush())
        }
        Format::Json => output::json(&mut std::io::stdout().lock(), &findings),
        Format::Sarif => output::sarif(&mut std::io::stdout().lock(), &findings),
    };
    let _ = written;

    let allowed = match cli.max_severity_ok {
        Allowed::Info => Severity::Info,
        Allowed::Warning => Severity::Warning,
    };
    if findings.iter().any(|f| f.severity > allowed) {
        FINDINGS
    } else {
        0
    }
}
