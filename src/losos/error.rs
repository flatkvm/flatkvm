//! What can go wrong, in words a person can act on.

use std::fmt;

/// Why `flatkvm` stopped.
#[derive(Debug)]
pub enum Error {
    /// The command line is wrong; the text says how.
    Usage(String),
    /// Libvirt refused, or is not there.
    Libvirt(derisk_libvirt::Error),
    /// The Flatpak machine cannot be copied; the text says why.
    Template(String),
    /// A program this needs failed or is missing.
    Tool(String),
    /// The guest agent said something unexpected, or nothing.
    Agent(String),
}

impl fmt::Display for Error {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Usage(text) | Error::Template(text) | Error::Tool(text) | Error::Agent(text) => {
                to.write_str(text)
            }
            Error::Libvirt(error) => write!(to, "libvirt: {error}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<derisk_libvirt::Error> for Error {
    fn from(error: derisk_libvirt::Error) -> Error {
        Error::Libvirt(error)
    }
}

/// `Result` with this crate's error.
pub type Result<T> = std::result::Result<T, Error>;
