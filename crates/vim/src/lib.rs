//! A UI-free vim engine. The app turns key events into [`KeyPress`]es,
//! calls [`Editor::handle`], and draws [`Editor::buffer`], the cursor and
//! the selection.
//!
//! Supported: normal / insert / visual / visual-line modes; counts;
//! `h j k l w b e W B E ge 0 ^ $ gg G { } % f t F T ; , n N * #`;
//! operators `d c y > <` with motions and text objects
//! (`iw aw i" a" i' a' i( a( ib i[ a[ i{ a{ iB i< a<`);
//! `x X s S D C Y p P J r ~ o O i a I A u Ctrl-r`; `/` and `?` search with
//! smart case; registers `"a`-`"z`, `"0`, `"_`, and the unnamed register
//! synced with the system clipboard.

mod buffer;
mod editor;

pub use buffer::{Buffer, Pos};
mod complete;
pub use complete::Completion;
pub use editor::{Clipboard, Editor, Effect, Formatter, Key, KeyPress, MemoryClipboard, Mode, Outcome, MATCH_LIMIT};

#[cfg(test)]
mod tests;
