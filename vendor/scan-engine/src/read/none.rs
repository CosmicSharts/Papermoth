//! For places without a text reader, such as a browser.

use super::Line;
use crate::{Cancel, Picture, Trouble};

pub(super) fn languages() -> Result<Vec<String>, Trouble> {
    Ok(vec![])
}
pub(super) fn read(_: &Picture, _: &[String], _: &Cancel) -> Result<Vec<Line>, Trouble> {
    Err(Trouble::CannotRead("there is no text reader here".into()))
}
