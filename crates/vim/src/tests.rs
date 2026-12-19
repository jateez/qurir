//! Key-sequence tests: type keys like a user, check text and cursor.

use crate::*;

/// Type a sequence. `<Esc>`, `<CR>`, `<BS>` and `<C-x>` are special keys.
fn feed(editor: &mut Editor, clip: &mut MemoryClipboard, keys: &str) {
    let mut chars = keys.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '<' && chars.peek().is_some_and(|n| n.is_ascii_uppercase()) {
            let name: String = chars.by_ref().take_while(|&c| c != '>').collect();
            let press = match name.as_str() {
                "Esc" => KeyPress::key(Key::Esc),
                "CR" => KeyPress::key(Key::Enter),
                "BS" => KeyPress::key(Key::Backspace),
                other if other.starts_with("C-") => KeyPress::ctrl(other.chars().nth(2).unwrap()),
                other => panic!("unknown key <{other}>"),
            };
            editor.handle(press, clip);
        } else {
            editor.handle(KeyPress::char(c), clip);
        }
    }
}

fn run(text: &str, keys: &str) -> (String, Pos, MemoryClipboard) {
    let mut editor = Editor::new(text);
    let mut clip = MemoryClipboard::default();
    feed(&mut editor, &mut clip, keys);
    (editor.text(), editor.cursor(), clip)
}

#[test]
fn delete_word_and_line() {
    assert_eq!(run("one two three", "dw").0, "two three");
    assert_eq!(run("one two three", "2dw").0, "three");
    assert_eq!(run("a\nb\nc", "jdd").0, "a\nc");
    assert_eq!(run("a\nb\nc", "d2j").0, "");
    assert_eq!(run("last word", "wdw").0, "last ");
}

#[test]
fn change_and_insert() {
    assert_eq!(run("hello world", "cwbye<Esc>").0, "bye world");
    assert_eq!(run("hello world", "ciwhey<Esc>").0, "hey world");
    assert_eq!(run("x", "Aend<Esc>").0, "xend");
    assert_eq!(run("  a", "obelow<Esc>").0, "  a\n  below");
    assert_eq!(run("{\"k\": \"old\"}", "foci\"new<Esc>").0, "{\"k\": \"new\"}");
    // On a closing quote, `ci"` changes the string that quote closes.
    assert_eq!(run("{\"k\": \"old\"}", "f\"llci\"new<Esc>").0, "{\"new\": \"old\"}");
}

#[test]
fn text_objects_in_json() {
    let json = "{\"a\": [1, 2, 3]}";
    assert_eq!(run(json, "f2di[").0, "{\"a\": []}");
    assert_eq!(run(json, "f2da[").0, "{\"a\": }");
    assert_eq!(run(json, "lci{x<Esc>").0, "{x}");
}

#[test]
fn yank_goes_to_the_system_clipboard() {
    let (_, _, clip) = run("alpha beta", "yiw");
    assert_eq!(clip.0.as_deref(), Some("alpha"));
    let (_, _, clip) = run("line one\nline two", "yy");
    assert_eq!(clip.0.as_deref(), Some("line one\n"));
}

#[test]
fn paste_from_clipboard_and_registers() {
    let mut editor = Editor::new("a\nb");
    let mut clip = MemoryClipboard(Some("pasted\n".into()));
    feed(&mut editor, &mut clip, "p");
    assert_eq!(editor.text(), "a\npasted\nb");

    let (text, _, _) = run("one two", "\"ayiwwviw\"ap");
    assert_eq!(text, "one one");

    // `"_` drops the text and leaves the clipboard alone.
    let (_, _, clip) = run("keep this", "\"_dw");
    assert_eq!(clip.0, None);
}

#[test]
fn visual_modes() {
    assert_eq!(run("abcdef", "lvlld").0, "aef");
    assert_eq!(run("1\n2\n3\n4", "jVjd").0, "1\n4");
    assert_eq!(run("a\nb", "Vj>").0, "  a\n  b");
}

#[test]
fn visual_text_objects() {
    // viw, vi[, vi{, va", then yank or delete the selection.
    let (_, _, clip) = run("alpha beta", "wviwy");
    assert_eq!(clip.0.as_deref(), Some("beta"));
    assert_eq!(run("{\"a\": [1, 2]}", "f1vi[d").0, "{\"a\": []}");
    assert_eq!(run("{\"a\": 1}", "lvi{d").0, "{}");
    assert_eq!(run("say \"hi there\" now", "fhva\"d").0, "say now");
    let (_, _, clip) = run("f(a, (b))", "fbvi(y");
    assert_eq!(clip.0.as_deref(), Some("b"));
}

#[test]
fn yank_reports_a_range_to_highlight() {
    let mut editor = Editor::new("alpha beta");
    let mut clip = MemoryClipboard::default();
    feed(&mut editor, &mut clip, "yiw");
    assert_eq!(editor.take_yank_highlight(), Some((Pos::new(0, 0), Pos::new(0, 5))));
    assert_eq!(editor.take_yank_highlight(), None, "flashes once");
    feed(&mut editor, &mut clip, "dw");
    assert_eq!(editor.take_yank_highlight(), None, "deletes do not flash");
}

#[test]
fn undo_redo() {
    assert_eq!(run("one two", "dwu").0, "one two");
    assert_eq!(run("one two", "dwu<C-r>").0, "two");
    assert_eq!(run("abc", "ixy<Esc>u").0, "abc");
}

#[test]
fn motions_and_search() {
    assert_eq!(run("a\nb\nc\nd", "G").1, Pos::new(3, 0));
    assert_eq!(run("a\nb\nc\nd", "G2gg").1, Pos::new(1, 0));
    assert_eq!(run("x(a(b)c)", "f(%").1, Pos::new(0, 7));
    assert_eq!(run("token id token", "/token<CR>").1, Pos::new(0, 9));
    assert_eq!(run("token id token", "/token<CR>n").1, Pos::new(0, 0));
    assert_eq!(run("a,b,c", "f,;").1, Pos::new(0, 3));
    assert_eq!(run("a,b,c", "2f,").1, Pos::new(0, 3));
}

#[test]
fn misc_commands() {
    assert_eq!(run("abc", "rx").0, "xbc");
    assert_eq!(run("abc", "~~").0, "ABc");
    assert_eq!(run("a\n  b", "J").0, "a b");
    assert_eq!(run("abc", "x").0, "bc");
    assert_eq!(run("abc def", "wD").0, "abc ");
}

#[test]
fn read_only_buffers_allow_motion_and_yank_only() {
    let mut editor = Editor::read_only("{\"token\": \"abc\"}");
    let mut clip = MemoryClipboard::default();
    feed(&mut editor, &mut clip, "ddxiq<Esc>f:wyi\"");
    assert_eq!(editor.text(), "{\"token\": \"abc\"}");
    assert_eq!(clip.0.as_deref(), Some("abc"));
}

#[test]
fn unhandled_keys_reach_the_ui() {
    let mut editor = Editor::new("x");
    let mut clip = MemoryClipboard::default();
    assert_eq!(editor.handle(KeyPress::char(':'), &mut clip), Outcome::Unhandled);
    assert_eq!(editor.handle(KeyPress::key(Key::Enter), &mut clip), Outcome::Unhandled);
}

#[test]
fn dot_repeats_the_last_change() {
    assert_eq!(run("a b c d", "dw..").0, "d");
    assert_eq!(run("one\ntwo\nthree", "ciwX<Esc>j0.").0, "X\nX\nthree");
    assert_eq!(run("x x x", "rYw.w.").0, "Y Y Y");
    // Motions and yanks don't replace the last change.
    assert_eq!(run("a b c", "dwwyiw.").0, "b ");
    assert_eq!(run("1\n2\n3\n4", "dd2.").0, "4");
}

#[test]
fn macros_record_and_replay() {
    // Wrap each line in quotes.
    assert_eq!(run("a\nb\nc", "qqI\"<Esc>A\"<Esc>jq2@q").0, "\"a\"\n\"b\"\n\"c\"");
    assert_eq!(run("1\n2\n3", "qwA,<Esc>jq@w@@").0, "1,\n2,\n3,");
}

#[test]
fn runaway_macros_stop() {
    // A macro that calls itself forever must return.
    let (text, _, _) = run("x", "qaix<Esc>@aq@a");
    assert!(text.len() < 200_000);
}

#[test]
fn jump_list() {
    let text = "a\nb\nc\nd\ne";
    assert_eq!(run(text, "G<C-o>").1, Pos::new(0, 0));
    assert_eq!(run(text, "G<C-o><C-i>").1, Pos::new(4, 0));
    assert_eq!(run(text, "3G/e<CR><C-o>").1, Pos::new(2, 0));
}

#[test]
fn scrolling_and_screen_lines() {
    let text: String = (0..100).map(|n| n.to_string()).collect::<Vec<_>>().join("\n");
    let mut editor = Editor::new(&text);
    let mut clip = MemoryClipboard::default();
    editor.set_view_lines(20);

    feed(&mut editor, &mut clip, "<C-f>");
    assert_eq!(editor.scroll_top(), 18);
    assert!(editor.cursor().line >= 18);

    // `zt` keeps the 8-line scrolloff margin, like vim.
    feed(&mut editor, &mut clip, "50Gzt");
    assert_eq!(editor.scroll_top(), 41);
    assert_eq!(editor.cursor().line, 49, "z commands never move the cursor");
    feed(&mut editor, &mut clip, "zz");
    assert_eq!(editor.scroll_top(), 39);

    feed(&mut editor, &mut clip, "L");
    assert_eq!(editor.cursor().line, 39 + 20 - 1 - 8);
    feed(&mut editor, &mut clip, "H");
    assert_eq!(editor.cursor().line, 39 + 8);

    // The view stops at the end of the text.
    feed(&mut editor, &mut clip, "G");
    assert_eq!(editor.scroll_top(), 80);
    feed(&mut editor, &mut clip, "<C-f>");
    assert_eq!(editor.scroll_top(), 80);
}

#[test]
fn tag_and_paragraph_objects() {
    assert_eq!(run("<p>hello <b>you</b></p>", "fydit").0, "<p>hello <b></b></p>");
    assert_eq!(run("<p>hello <b>you</b></p>", "fhdat").0, "");
    assert_eq!(run("<p>hello <b>you</b></p>", "fhcitx<Esc>").0, "<p>x</p>");
    assert_eq!(run("a\nb\n\nc", "dap").0, "c");
    assert_eq!(run("a\nb\n\nc", "Gdip").0, "a\nb\n");
    let (_, _, clip) = run("a\nb\n\nc", "yip");
    assert_eq!(clip.0.as_deref(), Some("a\nb\n"));
}

#[test]
fn equals_formats_with_the_given_formatter() {
    let mut editor = Editor::new("{\"a\":1}\nkeep");
    editor.set_formatter(Box::new(|text: &str| text.starts_with('{').then(|| "{\n  \"a\": 1\n}".to_string())));
    let mut clip = MemoryClipboard::default();
    feed(&mut editor, &mut clip, "==");
    assert_eq!(editor.text(), "{\n  \"a\": 1\n}\nkeep");
    feed(&mut editor, &mut clip, "u");
    assert_eq!(editor.text(), "{\"a\":1}\nkeep");
    // Text the formatter rejects is left alone.
    feed(&mut editor, &mut clip, "G==");
    assert_eq!(editor.text(), "{\"a\":1}\nkeep");
}

#[test]
fn substitute() {
    let mut editor = Editor::new("id: 1\nid: 2\nname: id");
    assert_eq!(editor.ex("%s/id/ID/g").unwrap(), "3 substitutions");
    assert_eq!(editor.text(), "ID: 1\nID: 2\nname: ID");
    editor.ex("u").ok();

    let mut editor = Editor::new("a-b a-b");
    editor.ex("s/(a)-(b)/\\2+\\1/").unwrap();
    assert_eq!(editor.text(), "b+a a-b");
    editor.ex("s/a-b/[&]/").unwrap();
    assert_eq!(editor.text(), "b+a [a-b]");

    let mut editor = Editor::new("x\ny\nz");
    editor.ex("2,3s/./-/").unwrap();
    assert_eq!(editor.text(), "x\n-\n-");
    assert!(editor.ex("s/nothing/x/").is_err());
    assert!(editor.ex("w").is_err(), ":w is for the UI");
    assert!(editor.ex("3").is_ok());
    assert_eq!(editor.cursor().line, 2);
}

#[test]
fn gx_asks_the_ui_to_open_urls() {
    let mut editor = Editor::read_only("see \"https://api.dev/docs\" here");
    let mut clip = MemoryClipboard::default();
    feed(&mut editor, &mut clip, "fhgx");
    assert_eq!(editor.take_effects(), vec![Effect::OpenUrl("https://api.dev/docs".into())]);
}

#[test]
fn ctrl_n_completes_from_the_buffer() {
    assert_eq!(run("request_id", "ore<C-n><Esc>").0, "request_id\nrequest_id");
    // Ctrl-n twice cycles to the next word; Ctrl-p goes back.
    assert_eq!(run("alpha alps", "oal<C-n><C-n><Esc>").0, "alpha alps\nalps");
    assert_eq!(run("alpha alps", "oal<C-n><C-n><C-p><Esc>").0, "alpha alps\nalpha");
    // Ctrl-e restores what was typed.
    assert_eq!(run("alpha", "oal<C-n><C-e><Esc>").0, "alpha\nal");
}

#[test]
fn auto_complete_menu_follows_typing() {
    let mut editor = Editor::new("Content-Type");
    editor.set_auto_complete(true);
    editor.set_completion_words(vec!["{{token}}".into()]);
    let mut clip = MemoryClipboard::default();

    feed(&mut editor, &mut clip, "oCon");
    assert_eq!(editor.completion().unwrap().items(), ["Content-Type"]);
    // Ctrl-y accepts the preselected first item.
    feed(&mut editor, &mut clip, "<C-y>");
    assert!(editor.completion().is_none());
    feed(&mut editor, &mut clip, ": {{to");
    assert_eq!(editor.completion().unwrap().items(), ["{{token}}"]);
    feed(&mut editor, &mut clip, "<C-y><Esc>");
    assert_eq!(editor.text(), "Content-Type\nContent-Type: {{token}}");
    assert!(editor.completion().is_none());
}

#[test]
fn long_lines_scroll_sideways() {
    let mut editor = Editor::new(&"x".repeat(100));
    let mut clip = MemoryClipboard::default();
    editor.set_view_cols(20);
    feed(&mut editor, &mut clip, "$");
    assert_eq!(editor.cursor().col, 99);
    assert_eq!(editor.scroll_left(), 99 + 4 + 1 - 20);
    feed(&mut editor, &mut clip, "0");
    assert_eq!(editor.scroll_left(), 0);
    feed(&mut editor, &mut clip, "30l");
    assert_eq!(editor.scroll_left(), 30 + 4 + 1 - 20);
    editor.scroll_cols(-100);
    assert_eq!(editor.scroll_left(), 0);
    assert_eq!(editor.cursor().col, 19, "cursor pulled back into view");
}

#[test]
fn undo_keeps_only_changed_lines_and_round_trips() {
    let text: String = (0..1000).map(|i| format!("line {i}\n")).collect();
    let mut editor = Editor::new(&text);
    let mut clip = MemoryClipboard::default();
    // Edit in the middle, delete lines, paste lines, change at the end.
    feed(&mut editor, &mut clip, "500Gxdd3jyy2pGoend<Esc>ggOtop<Esc>");
    // 1001 lines (the text ends in a newline), -1 dd, +2 from 2p, +1 o, +1 O.
    assert_eq!(editor.buffer.line_count(), 1001 - 1 + 2 + 1 + 1);
    let edited = editor.text();
    for _ in 0..5 {
        feed(&mut editor, &mut clip, "u");
    }
    assert_eq!(editor.text(), text, "undo restores the original exactly");
    for _ in 0..5 {
        feed(&mut editor, &mut clip, "<C-r>");
    }
    assert_eq!(editor.text(), edited, "redo replays every change");
    assert!(editor.text_equals(&edited));
    assert!(!editor.text_equals(&text));
}

#[test]
fn every_command_is_one_undo_step() {
    for keys in ["x", "dd", "yy2p", "2p", "oend<Esc>", "Otop<Esc>", "3x", "ciwnew<Esc>", "J", ">>", "~"] {
        let mut editor = Editor::new("one two\nthree\nfour");
        let mut clip = MemoryClipboard::default();
        feed(&mut editor, &mut clip, "yy");
        feed(&mut editor, &mut clip, keys);
        feed(&mut editor, &mut clip, "u");
        assert_eq!(editor.text(), "one two\nthree\nfour", "one `u` undoes all of `{keys}`");
    }
}

#[test]
fn a_change_that_changes_nothing_is_not_an_undo_step() {
    let mut editor = Editor::new("abc");
    let mut clip = MemoryClipboard::default();
    feed(&mut editor, &mut clip, "xu");
    feed(&mut editor, &mut clip, "i<Esc>"); // insert nothing
    feed(&mut editor, &mut clip, "u");
    assert_eq!(editor.text(), "abc", "the empty insert left no step, so nothing to undo");
}

#[test]
fn undo_history_is_bounded() {
    let mut editor = Editor::new("");
    let mut clip = MemoryClipboard::default();
    for _ in 0..1000 {
        feed(&mut editor, &mut clip, "ix<Esc>");
    }
    for _ in 0..1000 {
        feed(&mut editor, &mut clip, "u");
    }
    // Only the last 200 changes can be undone.
    assert_eq!(editor.text().len(), 800);
}

// ================================================================ vim off

fn plain(text: &str) -> (Editor, MemoryClipboard) {
    let mut editor = Editor::new(text);
    editor.set_modal(false);
    (editor, MemoryClipboard::default())
}

fn press(editor: &mut Editor, clip: &mut MemoryClipboard, key: Key, ctrl: bool, shift: bool) {
    editor.handle(KeyPress { key, ctrl, shift }, clip);
}

#[test]
fn vim_off_types_straight_away() {
    let (mut e, mut clip) = plain("");
    feed(&mut e, &mut clip, "hjkl dd:w");
    assert_eq!(e.text(), "hjkl dd:w", "letters are text, not commands");
    assert_eq!(e.mode(), Mode::Insert);
    press(&mut e, &mut clip, Key::Esc, false, false);
    feed(&mut e, &mut clip, "!");
    assert_eq!(e.text(), "hjkl dd:w!", "Esc doesn't leave typing");
}

#[test]
fn vim_off_shift_selects_and_typing_replaces() {
    let (mut e, mut clip) = plain("hello world");
    press(&mut e, &mut clip, Key::End, false, false);
    for _ in 0..5 {
        press(&mut e, &mut clip, Key::Left, false, true);
    }
    assert_eq!(e.selected_text().as_deref(), Some("world"));
    feed(&mut e, &mut clip, "qurir");
    assert_eq!(e.text(), "hello qurir");
    assert_eq!(e.selection(), None);

    // Ctrl+Shift+Left selects a word; Backspace deletes it.
    press(&mut e, &mut clip, Key::Left, true, true);
    press(&mut e, &mut clip, Key::Backspace, false, false);
    assert_eq!(e.text(), "hello ");
}

#[test]
fn vim_off_clipboard_keys() {
    let (mut e, mut clip) = plain("one two");
    feed(&mut e, &mut clip, "<C-a><C-c>");
    assert_eq!(clip.0.as_deref(), Some("one two"));
    press(&mut e, &mut clip, Key::End, false, false);
    feed(&mut e, &mut clip, " <C-v>");
    assert_eq!(e.text(), "one two one two");
    feed(&mut e, &mut clip, "<C-a><C-x>");
    assert_eq!(e.text(), "");
    assert_eq!(clip.0.as_deref(), Some("one two one two"));

    // Nothing selected: Ctrl-X cuts the line, like VS Code.
    let (mut e, mut clip) = plain("a\nb\nc");
    press(&mut e, &mut clip, Key::Down, false, false);
    feed(&mut e, &mut clip, "<C-x>");
    assert_eq!(e.text(), "a\nc");
    assert_eq!(clip.0.as_deref(), Some("b\n"));
}

#[test]
fn vim_off_undo_goes_a_word_at_a_time() {
    let (mut e, mut clip) = plain("");
    feed(&mut e, &mut clip, "hello big world");
    feed(&mut e, &mut clip, "<C-z>");
    assert_eq!(e.text(), "hello big ");
    feed(&mut e, &mut clip, "<C-z>");
    assert_eq!(e.text(), "hello ");
    feed(&mut e, &mut clip, "<C-y>");
    assert_eq!(e.text(), "hello big ");
    press(&mut e, &mut clip, Key::Char('z'), true, true);
    assert_eq!(e.text(), "hello big world", "Ctrl+Shift+Z redoes too");
}

#[test]
fn vim_off_mouse_and_lines() {
    let (mut e, mut clip) = plain("{\n  \"token\": \"abc\"\n}");
    e.click(Pos::new(1, 4));
    e.select_word();
    assert_eq!(e.selected_text().as_deref(), Some("token"));
    e.click(Pos::new(1, 0));
    e.drag_to(Pos::new(2, 1));
    assert_eq!(e.selected_text().as_deref(), Some("  \"token\": \"abc\"\n}"));
    e.click(Pos::new(0, 1));
    e.extend_to(Pos::new(1, 2));
    assert_eq!(e.selected_text().as_deref(), Some("\n  "), "shift-click extends");
    e.click(Pos::new(1, 3));
    e.select_line();
    assert_eq!(e.selected_text().as_deref(), Some("  \"token\": \"abc\"\n"));

    // Enter keeps the indent; Home goes to the indent, then column 0.
    let (mut e, mut clip2) = plain("  key");
    press(&mut e, &mut clip2, Key::End, false, false);
    press(&mut e, &mut clip2, Key::Enter, false, false);
    assert_eq!(e.text(), "  key\n  ");
    feed(&mut e, &mut clip2, "x");
    press(&mut e, &mut clip2, Key::Home, false, false);
    assert_eq!(e.cursor(), Pos::new(1, 2));
    press(&mut e, &mut clip2, Key::Home, false, false);
    assert_eq!(e.cursor(), Pos::new(1, 0));
    let _ = &mut clip;
}

#[test]
fn vim_off_leaves_app_keys_alone_and_read_only_stays() {
    let (mut e, mut clip) = plain("x");
    assert_eq!(e.handle(KeyPress::key(Key::Enter).with_ctrl(), &mut clip), Outcome::Unhandled, "Ctrl-Enter sends");
    assert_eq!(e.handle(KeyPress::ctrl('s'), &mut clip), Outcome::Unhandled, "Ctrl-S saves");
    assert_eq!(e.handle(KeyPress::key(Key::Esc), &mut clip), Outcome::Unhandled, "Esc with nothing selected");

    let mut r = Editor::read_only("response");
    r.set_modal(false);
    feed(&mut r, &mut clip, "abc<BS><C-x>");
    assert_eq!(r.text(), "response");
    feed(&mut r, &mut clip, "<C-a><C-c>");
    assert_eq!(clip.0.as_deref(), Some("response"), "but you can still copy");

    // Switching back to vim: Normal mode again.
    let (mut e, mut clip) = plain("ab");
    e.set_modal(true);
    feed(&mut e, &mut clip, "x");
    assert_eq!(e.text(), "b");
}

#[test]
fn find_bar_finds_counts_and_replaces() {
    let (mut e, _) = plain("token: abc\nname: Token\nother: token");
    e.set_search("token");
    assert_eq!(e.match_count(), (Some(1), 3), "smart case: all three, and the cursor is on the first");
    assert!(e.find_next(true, true));
    assert_eq!(e.selection(), Some((Pos::new(0, 0), Pos::new(0, 5))), "the first match is selected");
    assert_eq!(e.match_count(), (Some(1), 3));
    assert!(e.find_next(true, false));
    assert_eq!(e.match_count(), (Some(2), 3));
    assert!(e.find_next(false, false));
    assert_eq!(e.match_count(), (Some(1), 3), "and back");

    assert!(e.replace_match("KEY"));
    assert_eq!(e.text(), "KEY: abc\nname: Token\nother: token");
    assert_eq!(e.match_count(), (Some(1), 2), "moved on to the next match");
    assert_eq!(e.replace_all("key"), 2);
    assert_eq!(e.text(), "KEY: abc\nname: key\nother: key");
    feed_plain_undo(&mut e);
    assert_eq!(e.text(), "KEY: abc\nname: Token\nother: token", "replace all is one undo step");

    e.set_search("Token");
    assert_eq!(e.match_count().1, 1, "an uppercase letter makes it case-sensitive");
    e.set_search("");
    assert_eq!(e.match_count(), (None, 0));

    let mut r = Editor::read_only("a a");
    r.set_search("a");
    assert_eq!(r.replace_all("b"), 0, "read-only text isn't changed");
}

#[test]
fn line_edits_for_tables() {
    let (mut e, _) = plain("a: 1\nb: 2");
    e.set_line(1, "# b: 2");
    assert_eq!(e.text(), "a: 1\n# b: 2");
    e.remove_line(0);
    assert_eq!(e.text(), "# b: 2");
    e.append_line("");
    assert_eq!(e.text(), "# b: 2\n");
    assert_eq!(e.cursor(), Pos::new(1, 0));
    e.append_line("");
    assert_eq!(e.text(), "# b: 2\n", "an empty last line is reused");
    e.set_cursor(Pos::new(0, 99));
    assert_eq!(e.cursor(), Pos::new(0, 6));
}

fn feed_plain_undo(e: &mut Editor) {
    let mut clip = MemoryClipboard::default();
    e.handle(KeyPress::ctrl('z'), &mut clip);
}
