//! Ids that are lowercase UUIDs: unguessable, so each doubles as a capability, and safe to embed in a
//! NATS subject.

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("not a valid id: expected a lowercase, hyphenated UUID")]
pub struct InvalidId;

/// Only the canonical form is accepted, so one id has exactly one spelling (and one NATS subject).
pub(crate) fn parse(value: String) -> Result<String, InvalidId> {
    match uuid::Uuid::try_parse(&value) {
        Ok(id) if id.hyphenated().to_string() == value => Ok(value),
        _ => Err(InvalidId),
    }
}

/// Declares a UUID id newtype: generated, parsed (strictly), displayed and (de)serialized as a string.
macro_rules! uuid_id {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
        #[serde(try_from = "String", into = "String")]
        pub struct $name(String);

        impl $name {
            pub fn generate() -> Self {
                Self(uuid::Uuid::new_v4().to_string())
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl TryFrom<String> for $name {
            type Error = $crate::id::InvalidId;

            fn try_from(value: String) -> Result<Self, Self::Error> {
                $crate::id::parse(value).map(Self)
            }
        }

        impl std::str::FromStr for $name {
            type Err = $crate::id::InvalidId;

            fn from_str(value: &str) -> Result<Self, Self::Err> {
                Self::try_from(value.to_owned())
            }
        }

        impl From<$name> for String {
            fn from(id: $name) -> Self {
                id.0
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

pub(crate) use uuid_id;
