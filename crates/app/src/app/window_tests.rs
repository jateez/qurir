//! Drives the real window headlessly (GPUI's test platform: no screen, a fake
//! clipboard, no URL opening) against a small HTTP server on 127.0.0.1, then
//! closes it and checks nothing outlived it:
//!
//! - GPUI's leak detector: every view handle created since the snapshot is gone
//!   (catches cycles through tasks, subscriptions and entities);
//! - no spilled response bodies are left in the temp folder.
//!
//! The settings folder is a throwaway temp folder under `cfg(test)`, so this
//! never touches the real settings.

use super::*;
use gpui::{AnyWindowHandle, TestAppContext, WindowHandle};
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread::JoinHandle;

/// Big enough to be streamed to a temp file instead of kept in memory.
const BIG_BODY: usize = 17 * 1024 * 1024;

/// A tiny HTTP/1.1 server. Stops (and is joined) when dropped.
struct TestServer {
    addr: String,
    thread: Option<JoinHandle<()>>,
}

impl TestServer {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = format!("http://{}", listener.local_addr().unwrap());
        let thread = std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                if !serve(stream) {
                    break;
                }
            }
        });
        TestServer { addr, thread: Some(thread) }
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        let host = self.addr.trim_start_matches("http://");
        if let Ok(mut s) = TcpStream::connect(host) {
            let _ = s.write_all(b"GET /__stop HTTP/1.1\r\nHost: x\r\n\r\n");
        }
        if let Some(thread) = self.thread.take() {
            thread.join().unwrap();
        }
    }
}

/// Answer one request; `false` means stop the server.
fn serve(stream: TcpStream) -> bool {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut first = String::new();
    if reader.read_line(&mut first).is_err() {
        return true;
    }
    let path = first.split_whitespace().nth(1).unwrap_or("/").to_string();
    let (mut length, mut cookie) = (0usize, String::new());
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
            break;
        }
        let lower = line.to_ascii_lowercase();
        if let Some(v) = lower.strip_prefix("content-length:") {
            length = v.trim().parse().unwrap_or(0);
        }
        if lower.starts_with("cookie:") {
            cookie = line[7..].trim().to_string();
        }
    }
    let mut body = vec![0; length];
    let _ = reader.read_exact(&mut body);

    let (kind, extra, payload): (&str, &str, Vec<u8>) = match path.as_str() {
        "/__stop" => return false,
        "/login" => ("application/json", "Set-Cookie: sid=abc123; Path=/\r\n", br#"{"data":{"token":"tok-123","user":"tester"}}"#.to_vec()),
        "/me" => ("application/json", "", format!(r#"{{"cookie":"{cookie}"}}"#).into_bytes()),
        "/page" => ("text/html", "", b"<html><body><p>hi</p></body></html>".to_vec()),
        "/big" => ("text/plain", "", vec![b'x'; BIG_BODY]),
        _ => ("application/json", "", br#"{"ok":true}"#.to_vec()),
    };
    let head = format!("HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n", payload.len());
    let mut stream = stream;
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(&payload);
    true
}

fn spill_files() -> BTreeSet<PathBuf> {
    std::fs::read_dir(std::env::temp_dir().join("qurir")).map(|dir| dir.flatten().map(|e| e.path()).collect()).unwrap_or_default()
}

struct Driver<'a> {
    cx: &'a mut TestAppContext,
    window: WindowHandle<Qurir>,
}

impl Driver<'_> {
    fn any(&self) -> AnyWindowHandle {
        self.window.into()
    }

    /// Space-separated key names: `"escape"`, `"ctrl-enter"`, `"space"`.
    fn keys(&mut self, keys: &str) {
        let window = self.any();
        self.cx.simulate_keystrokes(window, keys);
    }

    /// Literal text, one key per character.
    fn type_text(&mut self, text: &str) {
        let window = self.any();
        self.cx.simulate_input(window, text);
    }

    fn command(&mut self, command: &str) {
        self.type_text(&format!(":{command}"));
        self.keys("enter");
    }

    /// Let timers (blink, chain progress) fire and tasks finish.
    fn settle(&mut self) {
        for _ in 0..5 {
            self.cx.executor().advance_clock(Duration::from_millis(200));
            self.cx.run_until_parked();
        }
    }

    fn read<R>(&mut self, f: impl FnOnce(&Qurir) -> R) -> R {
        self.window.update(self.cx, |q, _, _| f(q)).unwrap()
    }
}

/// Time per redraw with big content, e.g. on a cursor blink. Opt-in:
///   cargo test --release -p qurir frame_cost -- --ignored --nocapture
#[test]
#[ignore]
fn frame_cost() {
    let mut cx = TestAppContext::single();
    let window = cx.add_window(|window, cx| Qurir::new(None, Settings::default(), None, Session::default(), window, cx));
    let small_body = "{\"key\": \"value\", \"n\": 12345},\n".repeat(60); // a screenful
    let body = "{\"key\": \"value\", \"n\": 12345},\n".repeat(170_000); // ~5 MB
    let minified = format!("[{}]", "{\"key\":\"value\",\"n\":12345},".repeat(200_000)); // one 5 MB line
    window
        .update(&mut cx, |q, _, _| {
            q.body.editor.set_text(&small_body);
            q.response.editor.set_text(&small_body);
            q.response.language = Language::Json;
            q.pane = Pane::Request;
        })
        .unwrap();
    cx.run_until_parked();

    for (label, step) in
        [("screenful of text (baseline)", 0), ("5 MB body + 5 MB one-line response", 1), ("same, far right on the long line", 2)]
    {
        window
            .update(&mut cx, |q, _, _| match step {
                1 => {
                    q.body.editor.set_text(&body);
                    q.response.editor.set_text(&minified);
                }
                2 => q.response.editor.scroll_cols(4_000_000),
                _ => {}
            })
            .unwrap();
        let frames = 60;
        let started = Instant::now();
        let any: AnyWindowHandle = window.into();
        for _ in 0..frames {
            window
                .update(&mut cx, |q, _, cx| {
                    q.cursor_on = !q.cursor_on; // what a blink changes
                    cx.notify();
                })
                .unwrap();
            cx.update_window(any, |_, window, cx| {
                let _ = window.draw(cx);
            })
            .unwrap();
        }
        let per_frame = started.elapsed().as_secs_f64() * 1e3 / frames as f64;
        #[allow(clippy::print_stdout)] // printing the timing is the point
        {
            println!("redraw, {label}: {per_frame:.2} ms/frame");
        }
    }
}

/// Clicks land on the character under the mouse; double click selects a word;
/// dragging selects; tabs and Tab completion respond.
#[test]
fn mouse_and_command_line() {
    let mut cx = TestAppContext::single();
    let (view, cx) = cx.add_window_view(|window, cx| Qurir::new(None, Settings::default(), None, Session::default(), window, cx));
    cx.update(|window, cx| {
        view.update(cx, |q, _| {
            q.response.editor.set_text("first line\nsecond word here\nthird");
            q.pane = Pane::Request;
        });
        let _ = window.draw(cx);
    });

    // Where the response text was drawn, and where its 2nd line, 8th char is.
    let point_at = |cx: &mut gpui::VisualTestContext, line: usize, col: usize| {
        view.read_with(cx, |q, _| {
            let layout = q.response.layout_for_tests().expect("drawn");
            let x = f32::from(layout.bounds.origin.x) + layout.text_left + (col as f32 + 0.3) * layout.char_width;
            let y = f32::from(layout.bounds.origin.y) + (line as f32 + 0.5) * layout.line_height;
            gpui::point(px(x), px(y))
        })
    };
    let at = point_at(cx, 1, 7);
    cx.simulate_click(at, gpui::Modifiers::none());
    view.read_with(cx, |q, _| {
        assert_eq!(q.pane, Pane::Response, "a click focuses the pane");
        assert_eq!(q.response.editor.cursor(), Pos::new(1, 7), "and lands on the character");
    });

    // Double click: the word.
    cx.simulate_event(MouseDownEvent {
        position: at,
        modifiers: gpui::Modifiers::none(),
        button: MouseButton::Left,
        click_count: 2,
        first_mouse: false,
    });
    view.read_with(cx, |q, _| assert_eq!(q.response.editor.selection(), Some((Pos::new(1, 7), Pos::new(1, 11)))));

    // Drag from the start of line 0 to line 2.
    let (from, to) = (point_at(cx, 0, 0), point_at(cx, 2, 2));
    cx.simulate_click(from, gpui::Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, gpui::Modifiers::none());
    view.read_with(cx, |q, _| {
        assert_eq!(q.response.editor.mode(), Mode::Visual);
        assert_eq!(q.response.editor.selection(), Some((Pos::new(0, 0), Pos::new(2, 3))));
    });
    cx.simulate_keystrokes("escape");

    // Tab completes command names and arguments.
    cx.simulate_input(":them");
    cx.simulate_keystrokes("tab");
    view.read_with(cx, |q, _| assert_eq!(q.command.as_ref().map(|c| c.text().to_string()).as_deref(), Some("theme ")));
    cx.simulate_input("tokyo");
    cx.simulate_keystrokes("tab");
    view.read_with(cx, |q, _| {
        let text = q.command.as_ref().map(|c| c.text().to_string()).unwrap_or_default();
        assert!(text.to_lowercase().starts_with("theme tokyo"), "completed to {text}");
    });
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |q, _| assert!(q.command.is_none()));
}

/// `:body` switches the type; it's saved with the request and marks it changed.
#[test]
fn body_types() {
    let root = tempfile::tempdir().unwrap();
    Workspace::create(root.path(), "body test").unwrap();
    let start = root.path().to_path_buf();
    let mut cx = TestAppContext::single();
    let (view, cx) =
        cx.add_window_view(move |window, cx| Qurir::new(Some(start), Settings::default(), None, Session::default(), window, cx));
    let command = |cx: &mut gpui::VisualTestContext, line: &str| {
        cx.simulate_input(&format!(":{line}"));
        cx.simulate_keystrokes("enter");
    };

    command(cx, "new docs/upload");
    command(cx, "body multipart");
    view.update(cx, |q, _| q.body.editor.set_text("name=card\nscan=@/home/me/id-card.pdf"));
    view.read_with(cx, |q, _| {
        assert_eq!(q.body_type_name(), "multipart");
        assert!(q.is_dirty(), "a new type is an unsaved change");
    });
    command(cx, "w");
    view.update(cx, |q, _| {
        assert!(!q.is_dirty());
        let saved = q.workspace.request("docs/upload").unwrap().http();
        assert_eq!(saved.body.as_ref().map(|b| b.kind.as_str()), Some("multipart-form"));
        assert!(saved.body.unwrap().fields()[1].is_file());
        q.open_request(None);
        q.open_request(Some("docs/upload".into()));
        assert_eq!(q.body_type_name(), "multipart", "reopened with its type");
        q.pane = Pane::Request;
    });

    command(cx, "body none");
    view.read_with(cx, |q, _| assert!(q.body.text().is_empty() && q.is_dirty()));
    cx.simulate_keystrokes("u");
    view.read_with(cx, |q, _| assert_eq!(q.body.text(), "name=card\nscan=@/home/me/id-card.pdf", "u brings the body back"));
}

/// The next start opens the same request, pane and tab.
#[test]
fn restores_the_last_session() {
    let root = tempfile::tempdir().unwrap();
    Workspace::create(root.path(), "restore test").unwrap();
    let start = root.path().to_path_buf();

    let mut cx = TestAppContext::single();
    let first = start.clone();
    let (view, cx) =
        cx.add_window_view(move |window, cx| Qurir::new(Some(first), Settings::default(), None, Session::default(), window, cx));
    cx.simulate_input(":new one/a");
    cx.simulate_keystrokes("enter");
    cx.simulate_input(":w");
    cx.simulate_keystrokes("enter");
    cx.simulate_input(":new two/b");
    cx.simulate_keystrokes("enter");
    cx.simulate_input(":w");
    cx.simulate_keystrokes("enter");
    view.update(cx, |q, _| {
        q.open_request(Some("one/a".into()));
        q.move_pane(Pane::Response);
        q.response_tab = ResponseTab::Headers;
    });
    let session = cx.update(|window, cx| {
        view.read(cx).save_session(window);
        Session::load()
    });
    assert_eq!(session.request.as_deref(), Some("one/a"));

    let mut cx2 = TestAppContext::single();
    let (view2, cx2) = cx2.add_window_view(move |window, cx| Qurir::new(Some(start), Settings::default(), None, session, window, cx));
    view2.read_with(cx2, |q, _| {
        assert_eq!(q.current.as_deref(), Some("one/a"));
        assert_eq!(q.pane, Pane::Response);
        assert_eq!(q.response_tab, ResponseTab::Headers);
        assert_eq!(q.workspace.requests[q.sidebar_index].id, "one/a", "the sidebar points at it too");
    });
}

/// Moving through the theme picker previews; Esc undoes it, Enter keeps it.
#[test]
fn theme_picker_previews() {
    let mut cx = TestAppContext::single();
    let (view, cx) = cx.add_window_view(|window, cx| Qurir::new(None, Settings::default(), None, Session::default(), window, cx));
    let state = |cx: &mut gpui::VisualTestContext| {
        view.read_with(cx, |q, _| (q.theme.name.clone(), q.settings.dark_theme.clone(), q.settings.light_theme.clone()))
    };
    let before = state(cx);

    cx.simulate_keystrokes("escape space f t");
    view.read_with(cx, |q, _| {
        let picker = q.picker.as_ref().expect("theme picker open");
        assert_eq!(picker.chosen().map(|i| i.value.clone()), Some(before.0.clone()), "starts on the theme in use");
    });
    cx.simulate_keystrokes("ctrl-n");
    let previewed = state(cx);
    assert_ne!(previewed.0, before.0, "moving shows the next theme");
    assert_eq!((&previewed.1, &previewed.2), (&before.1, &before.2), "but saves nothing");
    cx.simulate_keystrokes("escape");
    assert_eq!(state(cx), before, "Esc puts it back");

    cx.simulate_keystrokes("space f t ctrl-n enter");
    let after = state(cx);
    assert_eq!(after.0, previewed.0);
    assert!(after.1 == after.0 || after.2 == after.0, "Enter saves it");
}

/// `:wrap` splits a long line over rows; clicks and the cursor follow them.
#[test]
fn wrapping_long_lines() {
    let mut cx = TestAppContext::single();
    let (view, cx) = cx.add_window_view(|window, cx| Qurir::new(None, Settings::default(), None, Session::default(), window, cx));
    let long = "x".repeat(5_000);
    let draw = |cx: &mut gpui::VisualTestContext| cx.update(|window, cx| drop(window.draw(cx)));
    view.update(cx, |q, _| {
        q.response.editor.set_text(&format!("{long}\nshort"));
        q.pane = Pane::Response;
    });
    cx.simulate_input(":wrap on");
    cx.simulate_keystrokes("enter");
    draw(cx);
    draw(cx); // the second frame uses the measured character width

    view.read_with(cx, |q, _| {
        assert!(q.settings.wrap);
        let rows = q.response.screen_rows_for_tests();
        assert!(rows.len() > 2 && rows[1] == (0, 1), "the long line takes several rows: {:?}", &rows[..3]);
    });

    // A click on the second row lands one row's worth of characters in.
    let (at, cols) = view.read_with(cx, |q, _| {
        let l = q.response.layout_for_tests().unwrap();
        let x = f32::from(l.bounds.origin.x) + l.text_left + 2.3 * l.char_width;
        let y = f32::from(l.bounds.origin.y) + 1.5 * l.line_height;
        (gpui::point(px(x), px(y)), q.response.position_at(gpui::point(px(x), px(y))).unwrap().col - 2)
    });
    cx.simulate_click(at, gpui::Modifiers::none());
    view.read_with(cx, |q, _| assert_eq!(q.response.editor.cursor(), Pos::new(0, cols + 2)));
    assert!(cols > 10, "one row holds {cols} characters");

    // `$` goes to the end of the 5000 characters; its row must be on screen.
    cx.simulate_keystrokes("$");
    draw(cx);
    view.read_with(cx, |q, _| {
        let end_row = (long.len() - 1) / cols;
        assert!(q.response.screen_rows_for_tests().contains(&(0, end_row)), "the cursor's row is shown");
    });

    // And `:wrap off` scrolls sideways again: one row per line.
    cx.simulate_input(":wrap off");
    cx.simulate_keystrokes("enter");
    draw(cx);
    view.read_with(cx, |q, _| assert_eq!(q.response.screen_rows_for_tests()[..2], [(0, 0), (1, 0)]));
}

/// The control: proves the leak detector is switched on in this build, so the
/// test below passing means something.
#[test]
#[should_panic(expected = "leak")]
fn the_leak_detector_catches_a_deliberate_leak() {
    struct Holder;
    let cx = TestAppContext::single();
    let snapshot = cx.update(|cx| cx.leak_detector_snapshot());
    let entity = cx.update(|cx| cx.new(|_| Holder));
    std::mem::forget(entity);
    cx.update(|cx| cx.assert_no_new_leaks(&snapshot));
}

#[test]
fn a_full_session_leaves_nothing_behind() {
    let server = TestServer::start();
    let root = tempfile::tempdir().unwrap();
    Workspace::create(root.path(), "leak test").unwrap();
    std::fs::create_dir_all(root.path().join("chains")).unwrap();
    std::fs::write(
        root.path().join("chains/login.yml"),
        "name: login\nsteps:\n  - request: auth/login\n    extract:\n      token: body.data.token\n  - request: user/me\n",
    )
    .unwrap();
    let spills_before = spill_files();

    let mut cx = TestAppContext::single();
    let snapshot = cx.update(|cx| cx.leak_detector_snapshot());
    let start = root.path().to_path_buf();
    let window = cx.add_window(move |window, cx| Qurir::new(Some(start), Settings::default(), None, Session::default(), window, cx));
    let mut d = Driver { cx: &mut cx, window };
    d.settle();
    let addr = server.addr.clone();

    // A request typed into the URL bar, saved, then sent.
    d.keys("A");
    d.type_text(&format!("{addr}/login"));
    d.keys("escape");
    assert_eq!(d.read(|q| q.url.text()), format!("GET {addr}/login"));
    d.command("w auth/login");
    d.keys("ctrl-enter");
    d.settle();
    let body = d.read(|q| q.response.text());
    assert!(body.contains("tok-123"), "response body: {body}");
    assert!(d.read(|q| q.history.is_some()));

    // Second request, with a header typed (and completed) in the headers tab.
    d.command("new user/me");
    d.keys("A");
    d.type_text(&format!("{addr}/me"));
    d.keys("escape ctrl-j tab");
    d.keys("i");
    d.type_text("X-Test: yes");
    d.keys("escape");
    d.command("w");
    assert!(d.read(|q| q.workspace.request("user/me").is_some()));

    // The chain: captures the token, and the cookie jar carries the session.
    d.command("chain login");
    d.settle();
    let report = d.read(|q| q.response.text());
    assert_eq!(report.matches("✓ 200").count(), 2, "chain report: {report}");
    assert_eq!(d.read(|q| q.vars.get("token").cloned()), Some("tok-123".to_string()));
    d.keys("ctrl-enter");
    d.settle();
    assert!(d.read(|q| q.response.text()).contains("sid=abc123"), "session cookie sent");

    // Vim editing in the body: insert, yank/paste, undo, macro, format, search.
    assert_eq!(d.read(|q| q.pane), Pane::Response);
    d.keys("ctrl-h");
    assert_eq!(d.read(|q| q.pane), Pane::Request, "Ctrl-h from the response goes to its left neighbour");
    d.keys("tab tab");
    assert_eq!(d.read(|q| q.request_tab), RequestTab::Body);
    d.keys("i");
    d.type_text(r#"{"a":1,"b":[1,2]}"#);
    d.keys("escape y y p u q a A");
    d.type_text(" ");
    d.keys("escape q 2 @ a g g = G / b enter");
    let formatted = d.read(|q| q.body.text());
    assert!(formatted.contains("\"b\": ["), "formatted body: {formatted}");

    // HTML and a body big enough to be streamed to disk, sent twice so the
    // first spill file has to be released.
    for path in ["page", "big", "big"] {
        d.command(&format!("new get/{path}"));
        assert_eq!(d.read(|q| q.pane), Pane::Url, ":new puts the cursor in the URL bar");
        d.keys("A");
        d.type_text(&format!("{addr}/{path}"));
        d.keys("escape ctrl-enter");
        d.settle();
    }
    let status = d.read(|q| q.status_line.clone());
    assert!(status.as_ref().is_some_and(|(code, _)| *code == 200), "status: {status:?}");
    assert!(spill_files().difference(&spills_before).count() <= 1, "old spills are deleted");

    // Pickers, the settings screen, copy as curl, themes.
    d.keys("space f t");
    d.type_text("tokyo");
    d.keys("enter");
    d.keys("space f f");
    d.type_text("login");
    d.keys("enter");
    d.keys("space f h escape space f c escape space y c");
    d.keys("space ,");
    d.keys("j j j j j l l h k escape");
    d.command("mode light");
    d.command("theme everforest");
    d.command("help");
    d.keys("escape");
    d.settle();

    // Many sends, to catch anything that grows per request.
    d.command("e auth/login");
    for _ in 0..25 {
        d.keys("ctrl-enter");
        d.cx.run_until_parked();
    }
    d.settle();

    // Close the window and check everything it owned is gone.
    let window = d.window;
    window.update(&mut cx, |_, window, _| window.remove_window()).unwrap();
    cx.run_until_parked();
    cx.update(|cx| cx.assert_no_new_leaks(&snapshot));
    cx.quit();
    cx.run_until_parked();
    drop(server);

    let left: Vec<_> = spill_files().difference(&spills_before).cloned().collect();
    assert!(left.is_empty(), "spilled bodies left behind: {left:?}");
}
