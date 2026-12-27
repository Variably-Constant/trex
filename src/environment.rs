//! The environment variables that set how TREX works.
//!
//! The library reads a variable the first time it needs the setting, and panics
//! there where the value is none that the variable takes, since a search has no
//! error to give for it. A program calls [`check`] before its first search and
//! reports a wrong value itself.

use std::fmt::Display;
use std::str::FromStr;

/// The value of the variable `name` without the spaces around it, or `None`
/// where the variable is not set or is blank.
///
/// # Errors
///
/// A value that is not text.
pub(crate) fn text_of(name: &str) -> Result<Option<String>, String> {
    match std::env::var(name) {
        Ok(text) if text.trim().is_empty() => Ok(None),
        Ok(text) => Ok(Some(text.trim().to_string())),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(std::env::VarError::NotUnicode(value)) => Err(format!("{name} is {value:?}, which is not text")),
    }
}

/// The number that the variable `name` gives, or `None` where the variable is
/// not set or is blank. `takes` names what the variable takes, for the error.
///
/// # Errors
///
/// A value that is no such number.
pub(crate) fn number_of<T>(name: &str, takes: &str) -> Result<Option<T>, String>
where
    T: FromStr,
    T::Err: Display,
{
    match text_of(name)? {
        None => Ok(None),
        Some(text) => match text.parse() {
            Ok(number) => Ok(Some(number)),
            Err(why) => Err(format!("{name} is {text:?}; it takes {takes} ({why})")),
        },
    }
}

/// Reads the variables that set how the library works, and gives what is wrong
/// with the first one whose value it does not take: `TREX_CPU_MAX`,
/// `TREX_CPU_EXTRAS`, `TREX_LATTICE_MEMORY`, `TREX_PARALLEL_LEX_THRESHOLD`,
/// `TREX_LEX_ROUTE` and `TREX_RESIDENT`, and those of the `compress` feature in
/// a build that has it.
///
/// # Errors
///
/// One line that names the variable, its value and what the variable takes.
pub fn check() -> Result<(), String> {
    crate::isa::cap_from_env()?;
    crate::isa::extras_from_env()?;
    crate::lattice::memory::from_variable()?;
    crate::parallel_lex::threshold_from_env()?;
    crate::lexer::route_from_env()?;
    crate::resident::off_from_env()?;
    #[cfg(feature = "compress")]
    crate::seam::shape_from_env()?;
    #[cfg(all(feature = "compress", feature = "gpu"))]
    crate::gpu::chunks_from_env()?;
    Ok(())
}
