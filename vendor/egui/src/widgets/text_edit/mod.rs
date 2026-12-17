mod builder;
mod completion;
mod output;
mod state;
mod text_buffer;

#[cfg(test)]
mod press_order_tests;

pub use {
    crate::text_selection::TextCursorState,
    builder::TextEdit,
    completion::{CompletionOutput, CompletionPopup, CompletionQuery, Suggestion},
    output::TextEditOutput,
    state::TextEditState,
    text_buffer::TextBuffer,
};
