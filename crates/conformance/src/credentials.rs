use std::collections::BTreeMap;
use std::fmt;

/// A shorter value would redact ordinary words out of every report.
const MIN_SECRET_LEN: usize = 8;

/// Who a supplied token belongs to. Agents' tokens are not supplied: a test has them issued.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Role {
    /// The reference instance's steward, who holds the lease on a test instance.
    Steward,
    /// The person who holds the lease.
    LeaseHolder,
    /// A person who holds a role and no lease, so neither of the others.
    RoleHolder,
}

impl Role {
    const ALL: [Role; 3] = [Role::Steward, Role::LeaseHolder, Role::RoleHolder];

    pub fn name(self) -> &'static str {
        match self {
            Role::Steward => "steward",
            Role::LeaseHolder => "lease-holder",
            Role::RoleHolder => "role-holder",
        }
    }
}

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
    UnknownName(usize),
    Duplicate(usize),
    Unset(usize),
    Unusable(usize),
    /// `role-holder` was given the token of this role, which another person holds.
    SamePerson(Role),
}

impl fmt::Display for CredentialError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let position = match self {
            CredentialError::Syntax(position)
            | CredentialError::UnknownName(position)
            | CredentialError::Duplicate(position)
            | CredentialError::Unset(position)
            | CredentialError::Unusable(position) => position,
            CredentialError::SamePerson(other) => {
                return write!(
                    f,
                    "the `role-holder` and `{}` credentials hold the same value, and they are two \
                     people",
                    other.name()
                );
            }
        };
        match position {
            1 => f.write_str("the first --credential")?,
            2 => f.write_str("the second --credential")?,
            3 => f.write_str("the third --credential")?,
            n => write!(f, "--credential number {n}")?,
        }
        match self {
            CredentialError::Syntax(_) => f.write_str(
                " is not NAME=VARIABLE: a role, then the environment variable that holds its token",
            ),
            CredentialError::UnknownName(_) => {
                f.write_str(": the name is not steward, lease-holder or role-holder")
            }
            CredentialError::Duplicate(_) => f.write_str(" repeats an earlier name"),
            CredentialError::Unset(_) => {
                f.write_str(": the environment variable it names is not set or is empty")
            }
            CredentialError::Unusable(_) => write!(
                f,
                ": the value must be at least {MIN_SECRET_LEN} printable ASCII characters with no \
                 spaces"
            ),
            CredentialError::SamePerson(_) => Ok(()),
        }
    }
}

impl std::error::Error for CredentialError {}

#[derive(Default)]
pub struct Credentials(BTreeMap<Role, Secret>);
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
            if variable.is_empty() || variable.contains('=') {
                return Err(CredentialError::Syntax(position));
            }
            let role = Role::ALL
                .into_iter()
                .find(|role| role.name() == name)
                .ok_or(CredentialError::UnknownName(position))?;
            let value = lookup(variable).unwrap_or_default();
            let value = value.trim();
            if value.is_empty() {
                return Err(CredentialError::Unset(position));
            }
            if value.len() < MIN_SECRET_LEN || !value.bytes().all(|b| b.is_ascii_graphic()) {
                return Err(CredentialError::Unusable(position));
            }
            if found.insert(role, Secret::new(value)).is_some() {
                return Err(CredentialError::Duplicate(position));
            }
        }
        if let Some(role_holder) = found.get(&Role::RoleHolder) {
            for other in [Role::LeaseHolder, Role::Steward] {
                if found
                    .get(&other)
                    .is_some_and(|t| t.expose() == role_holder.expose())
                {
                    return Err(CredentialError::SamePerson(other));
                }
            }
        }
        Ok(Credentials(found))
    }

    pub fn get(&self, role: Role) -> Option<&Secret> {
        self.0.get(&role)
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
    fn the_role_holder_is_a_different_person_from_the_other_two() {
        let load = |specs: &[&str]| {
            let specs: Vec<String> = specs.iter().map(|s| (*s).to_owned()).collect();
            Credentials::from_specs(&specs, |variable| Some(format!("token-of-{variable}")))
        };
        for other in [Role::LeaseHolder, Role::Steward] {
            let name = other.name();
            let error = load(&["role-holder=A", &format!("{name}=A")]).unwrap_err();
            assert_eq!(error, CredentialError::SamePerson(other));
            assert_eq!(
                error.to_string(),
                format!(
                    "the `role-holder` and `{name}` credentials hold the same value, and they are \
                     two people"
                )
            );
        }
        // On a test instance the steward holds the lease, so those two share a token.
        assert!(load(&["steward=A", "lease-holder=A", "role-holder=B"]).is_ok());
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
        assert_eq!(
            load("steward=V", None).unwrap_err(),
            CredentialError::Unset(1)
        );
        assert_eq!(
            load("steward=V", Some("short")).unwrap_err(),
            CredentialError::Unusable(1)
        );
        assert_eq!(
            load("agent=V", Some("long-enough")).unwrap_err(),
            CredentialError::UnknownName(1)
        );
        let twice = ["steward=V".to_owned(), "steward=W".to_owned()];
        let error = Credentials::from_specs(&twice, |_| Some("long-enough".into())).unwrap_err();
        assert_eq!(error, CredentialError::Duplicate(2));
        assert_eq!(
            error.to_string(),
            "the second --credential repeats an earlier name"
        );
        let ok = load("lease-holder=V", Some("long-enough\n")).unwrap();
        assert_eq!(ok.get(Role::LeaseHolder).unwrap().expose(), "long-enough");
        assert!(ok.get(Role::Steward).is_none());
        assert!(!format!("{ok:?}").contains("long-enough"));
    }
}
