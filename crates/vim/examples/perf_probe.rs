//! Rough timings for the editor's slow paths. Run in release:
//!   cargo run -p qurir-vim --release --example perf_probe
#![allow(clippy::print_stdout)] // printing the timings is the point

use std::time::Instant;

use qurir_vim::{Editor, KeyPress, MemoryClipboard};

fn keys(editor: &mut Editor, clip: &mut MemoryClipboard, keys: &str) {
    for c in keys.chars() {
        editor.handle(KeyPress::char(c), clip);
    }
}

fn time(label: &str, f: impl FnOnce()) {
    let started = Instant::now();
    f();
    println!("{label:<40} {:>8.2} ms", started.elapsed().as_secs_f64() * 1e3);
}

fn main() {
    let mut clip = MemoryClipboard::default();

    // A minified response: one long line of words.
    let line = "word ".repeat(40_000); // 200 KB
    let mut editor = Editor::new(&line);
    time("2000 x `w` at the start of a 200 KB line", || keys(&mut editor, &mut clip, &"w".repeat(2_000)));
    keys(&mut editor, &mut clip, "$");
    time("2000 x `b` at the end of a 200 KB line", || keys(&mut editor, &mut clip, &"b".repeat(2_000)));

    // A large request body.
    let body = "{\"key\": \"value\"},\n".repeat(300_000); // ~5 MB
    let mut editor = Editor::new(&body);
    keys(&mut editor, &mut clip, "150000G");
    time("50 x `x` on a 5 MB body", || keys(&mut editor, &mut clip, &"x".repeat(50)));
    time("50 x `u` on a 5 MB body", || keys(&mut editor, &mut clip, &"u".repeat(50)));
    assert_eq!(editor.text(), body, "undo restored the body");
    time("comparing a 5 MB body to saved text", || assert!(editor.text_equals(&body)));
}
