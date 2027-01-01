#![forbid(unsafe_code)]

mod usage;

use std::io::{self, Write};
use std::net::{SocketAddr, TcpListener, ToSocketAddrs};
use std::process::ExitCode;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use clap::{Parser, ValueEnum};
use geekofio_conformance::{
    BaseUrl, Config, Credentials, List, LogSink, Registry, Report, RunTime, run,
};

/// Run the geekofio conformance suite against a gateway over HTTP.
///
/// It has the 40 core tests, the 19 interface tests and 2 of the 47 reference tests. It cannot
/// drive I8 with one base URL, or C25 where the threshold is 300 dollars or more. A whole run
/// also cannot judge C25 where the threshold is within about 8 dollars under that, because the
/// other model tests' spend leaves it no room. It says a gateway conforms only when an unfiltered
/// run of the core and interface lists passes every other test of theirs that it can drive.
#[derive(Parser)]
#[command(
    version,
    after_help = "A test that writes runs only if GET /v0/published says the gateway is a test \
                  instance, at each base URL if they differ.\n\n\
                  Exit status: 0 if every selected test the suite can drive ran and passed; 1 if \
                  any failed; otherwise 2: the command was wrong, nothing was checked in a \
                  selected list, a test was errored (no connection, a timeout, an unreadable \
                  answer) or the run is incomplete. It is incomplete if a test was not run, \
                  because the suite has not written it, it lacks a credential or the model stand-in's address or it would write where it may not, or if the gateway \
                  answered no_executor, which reports the test as not built. A test the suite \
                  cannot drive yet is listed and counted as not checked, and does not change the \
                  status."
)]
struct Args {
    /// The gateway's base URL for agents, and for people too unless --people-url is given
    ///
    /// http or https. https trusts the system's root certificates, or only those in
    /// SSL_CERT_FILE or SSL_CERT_DIR if either is set.
    #[arg(verbatim_doc_comment)]
    base_url: String,

    /// The gateway's base URL for people, if it differs
    #[arg(long, value_name = "URL")]
    people_url: Option<String>,

    /// Take a role's token from the environment variable VARIABLE (repeatable)
    ///
    /// NAME is steward, lease-holder or role-holder. The role-holder is a different person from
    /// the other two. A test that lacks one it needs is not run.
    #[arg(
        long = "credential",
        value_name = "NAME=VARIABLE",
        verbatim_doc_comment
    )]
    credentials: Vec<String>,

    /// The host and port to serve the model stand-in on
    ///
    /// It is the address the test instance was started with, such as 127.0.0.1:8100. The
    /// stand-in speaks plain HTTP. A test that calls a model is not run without it.
    #[arg(long, value_name = "HOST:PORT", verbatim_doc_comment)]
    model_stand_in: Option<String>,

    /// Which list of tests to run
    ///
    /// required is core and interface, which every gateway must pass.
    #[arg(long, value_enum, default_value_t = Selection::Required)]
    list: Selection,

    /// Run the runner's self-tests instead of a list
    ///
    /// They expect the test server in this program's repository, prove nothing about a
    /// gateway and take no credential.
    #[arg(long, verbatim_doc_comment,
          conflicts_with_all = ["list", "credentials", "model_stand_in"])]
    selftest: bool,

    /// Run only the test with this ID (repeatable); a selected list left with no test counts as
    /// nothing checked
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

    /// Log each request and status to stderr, with a redacted body excerpt where a test allows it
    #[arg(long)]
    verbose: bool,
}

/// Listens on every address of the host, as a gateway may pick any of them. No error repeats
/// what was typed, which can be a token in the wrong place.
fn listen(address: &str) -> Result<Vec<TcpListener>, String> {
    let unusable =
        || "--model-stand-in must be a host and a port, and the host must resolve".to_owned();
    let mut addresses: Vec<SocketAddr> =
        address.to_socket_addrs().map_err(|_| unusable())?.collect();
    addresses.sort();
    addresses.dedup();
    if addresses.is_empty() {
        return Err(unusable());
    }
    let bound: io::Result<Vec<_>> = addresses.into_iter().map(TcpListener::bind).collect();
    bound.map_err(|e| {
        format!(
            "could not listen for the model stand-in on every address of the host: {}",
            e.kind()
        )
    })
}

#[derive(Clone, Copy, ValueEnum)]
enum Selection {
    Required,
    Core,
    Interface,
    Reference,
    All,
}

#[derive(Clone, Copy, ValueEnum)]
enum Format {
    Text,
    Json,
}

fn main() -> ExitCode {
    // A panic message can quote a secret, and the default hook prints it.
    std::panic::set_hook(Box::new(|_| {
        let _ = writeln!(
            std::io::stderr(),
            "a panic was caught; this is a bug in the runner"
        );
    }));
    let args = match Args::try_parse() {
        Ok(args) => args,
        Err(error) => return usage::report(&error),
    };
    match execute(args) {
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
            Selection::Required => vec![List::Core, List::Interface],
            Selection::Core => vec![List::Core],
            Selection::Interface => vec![List::Interface],
            Selection::Reference => vec![List::Reference],
            Selection::All => vec![List::Core, List::Interface, List::Reference],
        }
    };
    let agents = BaseUrl::parse(&args.base_url).map_err(|e| e.to_string())?;
    let people = match &args.people_url {
        Some(url) => BaseUrl::parse(url).map_err(|e| format!("--people-url: {e}"))?,
        None => agents.clone(),
    };
    let log = args.verbose.then(|| {
        Box::new(|line: &str| {
            // A closed stderr must not end the run.
            let _ = writeln!(std::io::stderr(), "{line}");
        }) as LogSink
    });
    let model_stand_in = args.model_stand_in.map(|text| listen(&text)).transpose()?;
    let model_stand_in = model_stand_in.unwrap_or_default();
    let config = Config {
        agents,
        people,
        lists,
        filter: args.filter,
        timeout: Duration::from_secs(args.timeout),
        credentials: Credentials::from_specs(&args.credentials, |name| std::env::var(name).ok())
            .map_err(|e| e.to_string())?,
        model_stand_in,
        log,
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
