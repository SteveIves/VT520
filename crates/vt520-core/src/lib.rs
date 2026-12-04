//! Headless VT520 terminal core. Bytes in, display snapshot and response bytes out.
//! No I/O and no rendering live here. See docs/ARCHITECTURE.md.

pub mod charset;
pub mod drcs;
pub mod parser;
pub mod screen;
mod terminal;

pub use screen::{Attr, Cell, Color, LineAttr};
pub use terminal::{KeyAction, KeyboardModes, Terminal, TerminalConfig};
