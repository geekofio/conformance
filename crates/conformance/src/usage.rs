//! Command line errors in fixed words. clap's own messages quote what was typed, and that can
//! be a token. Only names this program defines are repeated.

use std::io::Write;
use std::process::ExitCode;

use clap::Error;
use clap::error::{ContextKind, ErrorKind};

pub(crate) fn report(error: &Error) -> ExitCode {
    if matches!(
        error.kind(),
        ErrorKind::DisplayHelp | ErrorKind::DisplayVersion
    ) {
        return match error.print() {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::from(2),
        };
    }
    let _ = writeln!(std::io::stderr(), "error: {}; see --help", message(error));
    ExitCode::from(2)
}

fn message(error: &Error) -> String {
    // For these kinds the context holds this program's own option names.
    let ours = |kind| error.get(kind).map(ToString::to_string).unwrap_or_default();
    match error.kind() {
        ErrorKind::ArgumentConflict => {
            let (first, second) = (ours(ContextKind::InvalidArg), ours(ContextKind::PriorArg));
            if first == second {
                format!("`{first}` is given twice")
            } else {
                format!("`{first}` cannot be used with `{second}`")
            }
        }
        ErrorKind::InvalidValue | ErrorKind::ValueValidation => format!(
            "the value of `{}` is missing or not accepted",
            ours(ContextKind::InvalidArg)
        ),
        ErrorKind::MissingRequiredArgument => "the base URL is missing".to_owned(),
        ErrorKind::UnknownArgument => {
            "an argument is not recognized (not repeated here, in case it is a secret)".to_owned()
        }
        _ => "the command line could not be read".to_owned(),
    }
}
