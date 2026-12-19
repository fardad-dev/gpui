//! Android implementation details: task dispatch, displays and key mapping.

mod dispatcher;
mod display;
pub mod keymap;

pub use dispatcher::AndroidDispatcher;
pub use display::AndroidDisplay;
