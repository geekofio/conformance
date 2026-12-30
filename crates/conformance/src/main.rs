#![forbid(unsafe_code)]

use std::io::Write;
use std::process::ExitCode;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use clap::{Parser, ValueEnum};
use geekofio_conformance::{BaseUrl, Config, Credentials, List, Registry, Report, RunTime, run};

/// Run the geekofio conformance suite against a gateway over HTTP.
///
/// The suite has no conformance cases yet, so it cannot say whether a gateway conforms.
#[derive(Parser)]
#[command(
    version,
    after_help = "Exit status: 0 if every test that ran passed, 1 if any failed, \
                  2 if the command was wrong, nothing was selected, or a test could not be \
                  judged (no connection, a timeout, an unreadable answer). Tests that cannot \
                  be driven yet are listed as not run and do not change the status."
)]
struct Args {
    /// The gateway's base URL, http or https
    base_url: String,

    /// Send the token held in the environment variable VARIABLE as credential NAME (repeatable)
    #[arg(long = "credential", value_name = "NAME=VARIABLE")]
    credentials: Vec<String>,

    /// Which list of tests to run
    #[arg(long, value_enum, default_value_t = Selection::Core)]
    list: Selection,

    /// Run the runner's own two tests, for its stand-in server, instead of a list
    #[arg(long, conflicts_with = "list")]
    selftest: bool,

    /// Run only the test with this ID (repeatable)
    #[arg(long, value_name = "ID")]
    filter: Vec<String>,

    /// How to print the report
    #[arg(long, value_enum, default_value_t = Format::Text)]
    format: Format,

    /// Seconds to wait for each request, 1 to 600
    #[arg(long, value_name = "SECONDS", default_value_t = 10,
          value_parser = clap::value_parser!(u64).range(1..=600))]
    timeout: u64,

    /// Add when the run started and how long it took to the report
    #[arg(long)]
    run_time: bool,

    /// Log each request, status and a short redacted body excerpt to stderr
    #[arg(long)]
    verbose: bool,
}

#[derive(Clone, Copy, ValueEnum)]
enum Selection {
    Core,
    Reference,
    Both,
}

#[derive(Clone, Copy, ValueEnum)]
enum Format {
    Text,
    Json,
}

fn main() -> ExitCode {
    match execute(Args::parse()) {
        Ok(code) => ExitCode::from(code),
        Err(message) => {
            let _ = writeln!(std::io::stderr(), "error: {message}");
            ExitCode::from(2)
        }
    }
}

fn execute(args: Args) -> Result<u8, String> {
    let lists = if args.selftest {
        vec![List::Selftest]
    } else {
        match args.list {
            Selection::Core => vec![List::Core],
            Selection::Reference => vec![List::Reference],
            Selection::Both => vec![List::Core, List::Reference],
        }
    };
    let config = Config {
        base: BaseUrl::parse(&args.base_url).map_err(|e| e.to_string())?,
        lists,
        filter: args.filter,
        timeout: Duration::from_secs(args.timeout),
        credentials: Credentials::from_specs(&args.credentials, |name| std::env::var(name).ok())
            .map_err(|e| e.to_string())?,
        verbose: args.verbose,
    };
    let registry = Registry::standard().map_err(|e| e.to_string())?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("could not start: {e}"))?;

    let started = SystemTime::now();
    let clock = Instant::now();
    let mut report: Report = runtime
        .block_on(run(&registry, &config))
        .map_err(|e| e.to_string())?;
    if args.run_time {
        report.run = Some(RunTime {
            started_at_unix_seconds: started
                .duration_since(UNIX_EPOCH)
                .map_err(|_| "the system clock is before 1970".to_owned())?
                .as_secs(),
            duration_millis: u64::try_from(clock.elapsed().as_millis()).unwrap_or(u64::MAX),
        });
    }

    let output = match args.format {
        Format::Text => report.to_text(),
        Format::Json => report.to_json().map_err(|e| e.to_string())?,
    };
    std::io::stdout()
        .write_all(output.as_bytes())
        .map_err(|e| format!("could not write the report: {e}"))?;
    Ok(report.exit_code())
}
