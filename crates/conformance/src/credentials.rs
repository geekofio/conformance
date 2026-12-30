use std::collections::BTreeMap;
use std::fmt;

/// A shorter value would redact ordinary words out of every report.
const MIN_SECRET_LEN: usize = 8;

#[derive(Clone)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Secret(value.into())
    }

    pub(crate) fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret([redacted])")
    }
}

/// Which `--credential` is wrong, counted from 1. No variant holds text the user typed: a token
/// can be typed as the name, the variable or the value.
#[derive(Debug, PartialEq, Eq)]
pub enum CredentialError {
    Syntax(usize),
    Duplicate(usize),
    Unset(usize),
    Unusable(usize),
}

impl fmt::Display for CredentialError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (CredentialError::Syntax(position)
        | CredentialError::Duplicate(position)
        | CredentialError::Unset(position)
        | CredentialError::Unusable(position)) = self;
        match position {
            1 => f.write_str("the first --credential")?,
            2 => f.write_str("the second --credential")?,
            3 => f.write_str("the third --credential")?,
            n => write!(f, "--credential number {n}")?,
        }
        match self {
            CredentialError::Syntax(_) => f.write_str(
                " is not NAME=VARIABLE: a name in lowercase letters, digits and `-`, then the \
                 environment variable that holds the value",
            ),
            CredentialError::Duplicate(_) => f.write_str(" repeats an earlier name"),
            CredentialError::Unset(_) => {
                f.write_str(": the environment variable it names is not set or is empty")
            }
            CredentialError::Unusable(_) => write!(
                f,
                ": the value must be at least {MIN_SECRET_LEN} printable ASCII characters with no \
                 spaces"
            ),
        }
    }
}

impl std::error::Error for CredentialError {}

#[derive(Default)]
pub struct Credentials(BTreeMap<String, Secret>);

// The names are text the user typed.
impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Credentials([redacted])")
    }
}

impl Credentials {
    /// Reads each `NAME=VARIABLE` pair through `lookup`.
    pub fn from_specs(
        specs: &[String],
        lookup: impl Fn(&str) -> Option<String>,
    ) -> Result<Self, CredentialError> {
        let mut found = BTreeMap::new();
        for (position, spec) in (1..).zip(specs) {
            let (name, variable) = spec
                .split_once('=')
                .ok_or(CredentialError::Syntax(position))?;
            let name_ok = !name.is_empty()
                && name.len() <= 32
                && name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
            if !name_ok || variable.is_empty() || variable.contains('=') {
                return Err(CredentialError::Syntax(position));
            }
            let value = lookup(variable).unwrap_or_default();
            let value = value.trim();
            if value.is_empty() {
                return Err(CredentialError::Unset(position));
            }
            if value.len() < MIN_SECRET_LEN || !value.bytes().all(|b| b.is_ascii_graphic()) {
                return Err(CredentialError::Unusable(position));
            }
            if found.insert(name.to_owned(), Secret::new(value)).is_some() {
                return Err(CredentialError::Duplicate(position));
            }
        }
        Ok(Credentials(found))
    }

    pub fn get(&self, name: &str) -> Option<&Secret> {
        self.0.get(name)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn secrets(&self) -> impl Iterator<Item = &Secret> {
        self.0.values()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(spec: &str, value: Option<&str>) -> Result<Credentials, CredentialError> {
        Credentials::from_specs(&[spec.to_owned()], |_| value.map(str::to_owned))
    }

    #[test]
    fn errors_never_repeat_what_was_typed() {
        let pasted = "tok-0123456789abcdef";
        let errors = [
            load(pasted, None).unwrap_err(),
            load(&format!("steward={pasted}"), None).unwrap_err(),
            load("steward=VAR", Some("has a space in it")).unwrap_err(),
        ];
        for error in errors {
            let shown = format!("{error} {error:?}");
            assert!(!shown.contains(pasted), "{shown}");
            assert!(!shown.contains("has a space"), "{shown}");
        }
    }

    #[test]
    fn refuses_unset_short_and_repeated_credentials() {
        assert_eq!(load("a=V", None).unwrap_err(), CredentialError::Unset(1));
        assert_eq!(
            load("a=V", Some("short")).unwrap_err(),
            CredentialError::Unusable(1)
        );
        let twice = ["a=V".to_owned(), "a=W".to_owned()];
        let error = Credentials::from_specs(&twice, |_| Some("long-enough".into())).unwrap_err();
        assert_eq!(error, CredentialError::Duplicate(2));
        assert_eq!(
            error.to_string(),
            "the second --credential repeats an earlier name"
        );
        let ok = load("a=V", Some("long-enough\n")).unwrap();
        assert_eq!(ok.get("a").unwrap().expose(), "long-enough");
        assert!(!format!("{ok:?}").contains("long-enough"));
    }
}
