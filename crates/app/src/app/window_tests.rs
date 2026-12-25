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
        "/slow" => {
            std::thread::sleep(Duration::from_millis(120));
            ("application/json", "", br#"{"slow":true}"#.to_vec())
        }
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

/// These tests type vim keys; new installs start with vim off.
fn vim_settings() -> Settings {
    Settings { vim: true, ..Settings::default() }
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
    let window = cx.add_window(|window, cx| Qurir::new(None, vim_settings(), None, Session::default(), window, cx));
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

    let headers: String = (0..300).map(|i| format!("X-Header-{i}: {{{{value{i}}}}}\n")).collect();
    for (label, step) in [
        ("screenful of text (baseline)", 0),
        ("5 MB body + 5 MB one-line response", 1),
        ("same, far right on the long line", 2),
        ("300-row header table, unknown {{vars}} in red", 3),
        ("find bar open on the 5 MB response (\"3 of 999+\")", 4),
        ("25 tabs open, a 1 MB response stashed in each", 5),
    ] {
        window
            .update(&mut cx, |q, _, _| match step {
                1 => {
                    q.body.editor.set_text(&body);
                    q.response.editor.set_text(&minified);
                }
                2 => q.response.editor.scroll_cols(4_000_000),
                3 => {
                    q.headers.editor.set_text(&headers);
                    q.request_tab = RequestTab::Headers;
                }
                4 => {
                    q.response.editor.set_text(&body);
                    q.pane = Pane::Response;
                    q.open_find(false);
                    for c in "value".chars() {
                        q.find_key(KeyPress::char(c));
                    }
                }
                5 => {
                    let one_mb = "{\"key\": \"value\", \"n\": 12345},\n".repeat(34_000);
                    q.find = None;
                    for _ in 0..25 {
                        q.body.editor.set_text("{}"); // unsaved, so the tab is kept
                        q.response.editor.set_text(&one_mb);
                        q.status_line = Some(StatusInfo::new(200, "200 OK"));
                        q.open_in_tab(None);
                    }
                }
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
    let (view, cx) = cx.add_window_view(|window, cx| Qurir::new(None, vim_settings(), None, Session::default(), window, cx));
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
    let (view, cx) = cx.add_window_view(move |window, cx| Qurir::new(Some(start), vim_settings(), None, Session::default(), window, cx));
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
    let (view, cx) = cx.add_window_view(move |window, cx| Qurir::new(Some(first), vim_settings(), None, Session::default(), window, cx));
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
    let (view2, cx2) = cx2.add_window_view(move |window, cx| Qurir::new(Some(start), vim_settings(), None, session, window, cx));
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
    let (view, cx) = cx.add_window_view(|window, cx| Qurir::new(None, vim_settings(), None, Session::default(), window, cx));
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
    let (view, cx) = cx.add_window_view(|window, cx| Qurir::new(None, vim_settings(), None, Session::default(), window, cx));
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
    let window = cx.add_window(move |window, cx| Qurir::new(Some(start), vim_settings(), None, Session::default(), window, cx));
    let mut d = Driver { cx: &mut cx, window };
    d.settle();
    let addr = server.addr.clone();

    // A request typed into the URL bar, saved, then sent.
    d.keys("A");
    d.type_text(&format!("{addr}/login"));
    d.keys("escape");
    assert_eq!(d.read(|q| (q.method.clone(), q.url.text())), ("GET".to_string(), format!("{addr}/login")));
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
    d.keys("tab tab tab");
    assert_eq!(d.read(|q| q.request_tab), RequestTab::Body, "Body, Headers, Params, Auth, around");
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
    assert!(status.as_ref().is_some_and(|s| s.code == 200 && s.timing.is_some() && s.size.is_some()), "status: {status:?}");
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

    // Tabs (each keeps a draft and a response), find, the overlays, a drag
    // and drop: all hold state that must go with the window.
    d.keys("ctrl-t ctrl-t ctrl-w ctrl-shift-t ctrl-2 ctrl-1");
    d.command("find");
    d.type_text("tok");
    d.keys("enter escape");
    d.command("cookies");
    assert!(d.read(|q| q.current_cookies().iter().any(|c| c.name == "sid")), "the session cookie is listed");
    d.keys("escape");
    d.command("keys");
    d.keys("escape");
    d.window.update(d.cx, |q, _, _| q.drop_request("get/page", "auth", None)).unwrap();
    assert!(d.read(|q| q.workspace.request("auth/page").is_some()));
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

    // A restart: the session cookie is still there, and on disk it's sealed.
    let jars: Vec<_> = std::fs::read_dir(cookie_dir().unwrap()).unwrap().flatten().map(|e| e.path()).collect();
    assert!(!jars.is_empty(), "cookies were saved");
    for jar in &jars {
        assert!(!String::from_utf8_lossy(&std::fs::read(jar).unwrap()).contains("abc123"), "stored encrypted");
    }
    let mut cx = TestAppContext::single();
    let start = root.path().to_path_buf();
    let (view, cx) = cx.add_window_view(move |window, cx| Qurir::new(Some(start), vim_settings(), None, Session::default(), window, cx));
    view.update(cx, |q, _| q.toggle_overlay(overlays::Overlay::Cookies));
    view.read_with(cx, |q, _| {
        let cookies = q.current_cookies();
        assert!(cookies.iter().any(|c| c.name == "sid" && c.value == "abc123"), "{cookies:?}");
    });
    // "Keep cookies" off: the saved ones are removed.
    view.update(cx, |q, _| {
        q.settings.remember_cookies = false;
        q.forget_saved_cookies();
    });
    assert!(!cookie_dir().unwrap().exists());
}

// ================================================================ vim off, mouse, curl, Postman

/// A new install: no vim. Typing goes straight in, the usual shortcuts work,
/// and Ctrl-Shift-P finds every command.
#[test]
fn vim_off_works_like_a_normal_app() {
    let root = tempfile::tempdir().unwrap();
    Workspace::create(root.path(), "plain").unwrap();
    let start = root.path().to_path_buf();
    let mut cx = TestAppContext::single();
    let (view, cx) =
        cx.add_window_view(move |window, cx| Qurir::new(Some(start), Settings::default(), None, Session::default(), window, cx));
    view.update(cx, |q, _| q.pane = Pane::Url);

    cx.simulate_input("https://api.dev/users");
    view.read_with(cx, |q, _| {
        assert!(!q.settings.vim);
        assert_eq!(q.url.text(), "https://api.dev/users", "no i needed");
    });
    cx.simulate_keystrokes("ctrl-a");
    cx.simulate_input("https://api.dev/orders");
    view.read_with(cx, |q, _| assert_eq!(q.url.text(), "https://api.dev/orders", "typing replaces the selection"));
    cx.simulate_keystrokes("shift-left shift-left shift-left shift-left shift-left shift-left backspace");
    view.read_with(cx, |q, _| assert_eq!(q.url.text(), "https://api.dev/"));
    cx.simulate_keystrokes("ctrl-z");
    view.read_with(cx, |q, _| assert_eq!(q.url.text(), "https://api.dev/orders"));

    // Tab leaves the URL bar for the body; Enter there is a new line.
    cx.simulate_keystrokes("tab");
    cx.simulate_input("{");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("}");
    view.read_with(cx, |q, _| {
        assert_eq!(q.pane, Pane::Request);
        assert_eq!(q.body.text(), "{\n}");
    });

    // Ctrl-Shift-P: the palette, searched in plain words.
    cx.simulate_keystrokes("ctrl-shift-p");
    cx.simulate_input("dark mode");
    cx.simulate_keystrokes("enter");
    view.read_with(cx, |q, _| assert_eq!(q.settings.theme_mode, ThemeMode::Dark));

    // Ctrl-, settings, Esc closes; Ctrl-E environments (none here: a note).
    cx.simulate_keystrokes("ctrl-,");
    view.read_with(cx, |q, _| assert!(q.settings_row.is_some()));
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |q, _| assert!(q.settings_row.is_none()));

    // Ctrl-S on a new request asks for a name: save it through the palette.
    cx.simulate_keystrokes("ctrl-shift-p");
    cx.simulate_input("save as");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("orders/list");
    cx.simulate_keystrokes("enter");
    view.read_with(cx, |q, _| {
        assert_eq!(q.current.as_deref(), Some("orders/list"));
        assert!(!q.is_dirty());
    });

    // Turning vim on: Normal mode again.
    cx.simulate_keystrokes("ctrl-shift-p");
    cx.simulate_input("vim keys");
    cx.simulate_keystrokes("enter");
    view.read_with(cx, |q, _| {
        assert!(q.settings.vim);
        assert_eq!(q.body.editor.mode(), Mode::Normal);
    });
}

/// The method button's menu, right-click menus, and asking before delete.
#[test]
fn menus_and_the_method_button() {
    let root = tempfile::tempdir().unwrap();
    Workspace::create(root.path(), "menus").unwrap();
    let start = root.path().to_path_buf();
    let mut cx = TestAppContext::single();
    let (view, cx) =
        cx.add_window_view(move |window, cx| Qurir::new(Some(start), Settings::default(), None, Session::default(), window, cx));
    let run = |cx: &mut gpui::VisualTestContext, line: &str| {
        let line = line.to_string();
        cx.update(|window, cx| view.update(cx, |q, cx| q.run_command(&line, window, cx)));
    };
    run(cx, "new shop/order");
    view.update(cx, |q, _| q.url.editor.set_text("https://api.dev/orders"));

    // Method: the menu opens on the current one; Down Down Enter picks PUT.
    view.update(cx, |q, _| q.open_method_menu(gpui::point(px(10.), px(10.))));
    view.read_with(cx, |q, _| assert_eq!(q.menu.as_ref().map(|m| m.selected), Some(0)));
    cx.simulate_keystrokes("down down enter");
    view.read_with(cx, |q, _| {
        assert!(q.menu.is_none());
        assert_eq!(q.method, "PUT");
        assert_eq!(q.url.text(), "https://api.dev/orders", "the URL bar holds only the URL");
        assert!(q.is_dirty(), "a new method is an unsaved change");
    });
    cx.simulate_keystrokes("ctrl-s");
    view.read_with(cx, |q, _| assert_eq!(q.workspace.request("shop/order").unwrap().http().method, "PUT"));

    // A method typed into the URL bar still works, and moves to the button on save.
    view.update(cx, |q, _| q.url.editor.set_text("PATCH https://api.dev/orders/1"));
    cx.simulate_keystrokes("ctrl-s");
    view.read_with(cx, |q, _| {
        assert_eq!((q.method.as_str(), q.url.text().as_str()), ("PATCH", "https://api.dev/orders/1"));
        assert_eq!(q.workspace.request("shop/order").unwrap().http().url, "https://api.dev/orders/1");
    });

    // Duplicate and rename from the request's right-click menu.
    view.update(cx, |q, _| q.open_request_menu("shop/order".into(), gpui::point(px(10.), px(10.))));
    let index = view.read_with(cx, |q, _| q.menu.as_ref().unwrap().items.iter().position(|i| i.label == "Duplicate").unwrap());
    cx.update(|window, cx| view.update(cx, |q, cx| q.choose_menu_item(index, window, cx)));
    view.read_with(cx, |q, _| assert_eq!(q.current.as_deref(), Some("shop/order-copy")));
    run(cx, "rename shop/refund");
    view.read_with(cx, |q, _| {
        assert_eq!(q.current.as_deref(), Some("shop/refund"));
        assert!(q.workspace.request("shop/order-copy").is_none());
        assert!(root.path().join("requests/shop/refund.yml").exists());
    });

    // Delete asks first; Enter alone lands on Cancel.
    view.update(cx, |q, _| q.open_request_menu("shop/refund".into(), gpui::point(px(10.), px(10.))));
    let index = view.read_with(cx, |q, _| q.menu.as_ref().unwrap().items.iter().position(|i| i.label.starts_with("Delete")).unwrap());
    cx.update(|window, cx| view.update(cx, |q, cx| q.choose_menu_item(index, window, cx)));
    cx.simulate_keystrokes("enter");
    view.read_with(cx, |q, _| assert!(q.workspace.request("shop/refund").is_some(), "Cancel kept it"));
    view.update(cx, |q, _| q.confirm_delete("shop/refund".into(), gpui::point(px(10.), px(10.))));
    cx.simulate_keystrokes("up enter");
    view.read_with(cx, |q, _| {
        assert!(q.workspace.request("shop/refund").is_none());
        assert!(!root.path().join("requests/shop/refund.yml").exists());
        assert_eq!(q.current.as_deref(), Some("shop/order"), "the neighbour opens");
    });
}

/// Right-click in a text pane: Copy / Select all; a click outside a menu
/// closes it.
#[test]
fn right_click_and_clicking_away() {
    let mut cx = TestAppContext::single();
    let (view, cx) = cx.add_window_view(|window, cx| Qurir::new(None, Settings::default(), None, Session::default(), window, cx));
    cx.update(|window, cx| {
        view.update(cx, |q, _| q.response.editor.set_text("{\"token\": \"abc\"}"));
        let _ = window.draw(cx);
    });
    let at = view.read_with(cx, |q, _| {
        let layout = q.response.layout_for_tests().expect("drawn");
        let x = f32::from(layout.bounds.origin.x) + layout.text_left + 3.3 * layout.char_width;
        let y = f32::from(layout.bounds.origin.y) + 0.5 * layout.line_height;
        gpui::point(px(x), px(y))
    });
    cx.simulate_event(MouseDownEvent {
        position: at,
        modifiers: gpui::Modifiers::none(),
        button: MouseButton::Right,
        click_count: 1,
        first_mouse: false,
    });
    view.read_with(cx, |q, _| {
        assert_eq!(q.pane, Pane::Response);
        let labels: Vec<&str> = q.menu.as_ref().expect("a menu").items.iter().map(|i| i.label.as_str()).collect();
        assert!(labels.contains(&"Copy") && !labels.contains(&"Paste"), "read-only: no paste ({labels:?})");
    });
    let select_all = view.read_with(cx, |q, _| q.menu.as_ref().unwrap().items.iter().position(|i| i.label == "Select all").unwrap());
    cx.update(|window, cx| view.update(cx, |q, cx| q.choose_menu_item(select_all, window, cx)));
    view.read_with(cx, |q, _| assert_eq!(q.response.editor.selected_text().as_deref(), Some("{\"token\": \"abc\"}")));

    // Double-click with vim off selects the word; a click elsewhere closes a menu.
    cx.update(|window, cx| {
        let _ = window.draw(cx);
    });
    cx.simulate_event(MouseDownEvent {
        position: at,
        modifiers: gpui::Modifiers::none(),
        button: MouseButton::Left,
        click_count: 2,
        first_mouse: false,
    });
    view.read_with(cx, |q, _| assert_eq!(q.response.editor.selected_text().as_deref(), Some("token")));
    view.update(cx, |q, _| q.open_new_menu(gpui::point(px(5.), px(5.))));
    cx.update(|window, cx| {
        let _ = window.draw(cx);
    });
    cx.simulate_click(gpui::point(px(900.), px(700.)), gpui::Modifiers::none());
    view.read_with(cx, |q, _| assert!(q.menu.is_none(), "clicking away closes it"));
}

/// A curl command pasted with its response: a new request, and the
/// response as its sample. Without a workspace request yet, the sample waits
/// for the first save.
#[test]
fn curl_paste_with_a_response_becomes_a_sample() {
    let root = tempfile::tempdir().unwrap();
    Workspace::create(root.path(), "pasted").unwrap();
    let start = root.path().to_path_buf();
    let mut cx = TestAppContext::single();
    let (view, cx) =
        cx.add_window_view(move |window, cx| Qurir::new(Some(start), Settings::default(), None, Session::default(), window, cx));
    let paste =
        "curl -i 'https://api.dev/orders/7' -H 'Accept: application/json'\nHTTP/1.1 200 OK\ncontent-type: application/json\n\n{\"id\":7}";

    let message = view.update(cx, |q, _| q.apply_curl(paste, true, None)).unwrap();
    view.read_with(cx, |q, _| {
        assert!(message.contains("sample"), "{message}");
        let id = q.current.clone().unwrap();
        assert_eq!(id, "get-orders-7");
        let entry = q.workspace.request(&id).unwrap();
        assert_eq!(entry.file.samples[0].response.status, 200);
        assert_eq!(q.url.text(), "https://api.dev/orders/7");
        assert!(q.response.text().contains("\"id\": 7"), "the response shows, pretty");
    });

    // Fill a fresh request: the sample is kept once it's saved.
    view.update(cx, |q, _| q.open_request(None));
    view.update(cx, |q, _| {
        q.apply_curl("curl -X POST https://api.dev/orders --data-raw '{\"qty\":1}'\nHTTP/2 201\n\n{\"id\":8}", false, None)
    })
    .unwrap();
    view.read_with(cx, |q, _| {
        assert_eq!(q.method, "POST");
        assert!(q.pending_sample.is_some());
    });
    let saved = view.update(cx, |q, _| q.save(Some("orders/create"))).unwrap();
    view.read_with(cx, |q, _| {
        assert!(saved.contains("sample"), "{saved}");
        assert_eq!(q.workspace.request("orders/create").unwrap().file.samples[0].response.status, 201);
        assert!(q.pending_sample.is_none());
    });

    // Ctrl-V of a curl command in the URL bar fills the request.
    cx.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string("curl https://api.dev/health".into())));
    view.update(cx, |q, _| {
        q.open_request(None);
        q.pane = Pane::Url;
    });
    cx.simulate_keystrokes("ctrl-v");
    view.read_with(cx, |q, _| assert_eq!((q.method.as_str(), q.url.text().as_str()), ("GET", "https://api.dev/health")));
}

/// `:export` writes what Postman imports.
#[test]
fn export_to_postman() {
    let root = tempfile::tempdir().unwrap();
    Workspace::create(root.path(), "Shop").unwrap();
    let out = tempfile::tempdir().unwrap();
    let start = root.path().to_path_buf();
    let mut cx = TestAppContext::single();
    let (view, cx) =
        cx.add_window_view(move |window, cx| Qurir::new(Some(start), Settings::default(), None, Session::default(), window, cx));
    let run = |cx: &mut gpui::VisualTestContext, line: String| {
        cx.update(|window, cx| view.update(cx, |q, cx| q.run_command(&line, window, cx)));
    };
    run(cx, "new orders/list".into());
    run(cx, format!("export {}", out.path().display()));
    view.read_with(cx, |q, _| assert!(matches!(&q.note, Some(Note::Info(m)) if m.contains("Exported 1 requests")), "{:?}", q.note));
    let collection = std::fs::read_to_string(out.path().join("shop.postman_collection.json")).unwrap();
    assert!(collection.contains("\"schema\""));
    assert!(collection.contains("\"list\""));
}

/// What the Windows dialogs hand back: a plain folder becomes a new
/// workspace; several Postman files import collections first.
#[test]
fn browsed_paths() {
    let plain = tempfile::tempdir().unwrap();
    let mut cx = TestAppContext::single();
    let (view, cx) = cx.add_window_view(|window, cx| Qurir::new(None, Settings::default(), None, Session::default(), window, cx));

    let folder = plain.path().join("my-api");
    std::fs::create_dir(&folder).unwrap();
    let message = view.update(cx, |q, _| q.use_browsed(dialogs::Browse::Workspace, std::slice::from_ref(&folder))).unwrap();
    assert!(message.starts_with("Started a new workspace"), "{message}");
    assert!(folder.join("opencollection.yml").is_file());
    view.read_with(cx, |q, _| assert_eq!(q.workspace.name(), "my-api"));

    // Opening it again just opens it.
    let message = view.update(cx, |q, _| q.use_browsed(dialogs::Browse::Workspace, std::slice::from_ref(&folder))).unwrap();
    assert_eq!(message, "Opened my-api");

    let files = tempfile::tempdir().unwrap();
    let env = files.path().join("dev.postman_environment.json");
    let collection = files.path().join("shop.postman_collection.json");
    std::fs::write(&env, r#"{"name":"dev","values":[{"key":"baseUrl","value":"https://api.dev","enabled":true}]}"#).unwrap();
    std::fs::write(
        &collection,
        r#"{"info":{"name":"Shop","schema":"https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},
            "item":[{"name":"list","request":{"method":"GET","url":"{{baseUrl}}/orders"}}]}"#,
    )
    .unwrap();
    let message = view.update(cx, |q, _| q.use_browsed(dialogs::Browse::Import, &[env.clone(), collection.clone()])).unwrap();
    assert!(message.starts_with("Imported 1 requests"), "collection first: {message}");
    view.read_with(cx, |q, _| {
        assert_eq!(q.workspace.requests.len(), 1);
        assert!(q.workspace.environment("dev").is_some());
    });
}

/// Add an environment from the menu's command, fill it in, save; the
/// variables are used right away. Esc with changes asks once.
#[test]
fn add_and_edit_an_environment() {
    let root = tempfile::tempdir().unwrap();
    Workspace::create(root.path(), "envs").unwrap();
    let start = root.path().to_path_buf();
    let mut cx = TestAppContext::single();
    let (view, cx) =
        cx.add_window_view(move |window, cx| Qurir::new(Some(start), Settings::default(), None, Session::default(), window, cx));
    let run = |cx: &mut gpui::VisualTestContext, line: &str| {
        let line = line.to_string();
        cx.update(|window, cx| view.update(cx, |q, cx| q.run_command(&line, window, cx)));
    };

    run(cx, "env new staging");
    view.read_with(cx, |q, _| {
        assert_eq!(q.environment.as_deref(), Some("staging"), "the new one is selected");
        assert_eq!(q.pane, Pane::Env);
        let editor = q.env_editor.as_ref().expect("editor open");
        assert!(editor.text.text().contains("baseUrl = \n"));
    });

    // Type a value after "baseUrl = " and a new variable, as a user would.
    cx.simulate_keystrokes("end");
    cx.simulate_input("https://staging.api");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("region = ap-1");
    cx.simulate_keystrokes("ctrl-s");
    view.read_with(cx, |q, _| {
        let env = q.workspace.environment("staging").unwrap();
        let names: Vec<_> = env.file.variables.iter().map(|v| (v.name.as_str(), v.value.as_deref())).collect();
        assert_eq!(names, vec![("baseUrl", Some("https://staging.api")), ("region", Some("ap-1"))]);
        assert_eq!(q.vars.get("region").map(String::as_str), Some("ap-1"), "in use straight away");
        assert!(!q.env_editor.as_ref().unwrap().is_dirty());
    });

    // A change, then Esc: asks; Esc again closes without saving.
    cx.simulate_input("x");
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |q, _| assert!(q.env_editor.is_some(), "first Esc only warns"));
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |q, _| {
        assert!(q.env_editor.is_none());
        assert_eq!(q.pane, Pane::Url, "back where we were");
        assert_eq!(q.workspace.environment("staging").unwrap().file.variables[1].value.as_deref(), Some("ap-1"));
    });

    // A mistake is reported, not saved.
    run(cx, "env edit");
    view.update(cx, |q, _| q.env_editor.as_mut().unwrap().text.editor.set_text("two words = 1"));
    cx.simulate_keystrokes("ctrl-s");
    view.read_with(cx, |q, _| assert!(matches!(&q.note, Some(Note::Error(m)) if m.contains("usable variable name")), "{:?}", q.note));

    // The method menu colours each method.
    view.update(cx, |q, _| {
        q.env_editor = None;
        q.pane = Pane::Url;
        q.open_method_menu(gpui::point(px(10.), px(10.)));
        let menu = q.menu.as_ref().unwrap();
        let get = menu.items.iter().find(|i| i.label == "GET").unwrap();
        let delete = menu.items.iter().find(|i| i.label == "DELETE").unwrap();
        assert!(get.color.is_some() && get.color != delete.color);
    });
}

// ================================================================ tabs, find, tables, auth

/// A plain (vim off) window on a fresh workspace, with a `run` for commands.
fn plain_window(name: &str) -> (tempfile::TempDir, gpui::Entity<Qurir>, &'static mut gpui::VisualTestContext) {
    let root = tempfile::tempdir().unwrap();
    Workspace::create(root.path(), name).unwrap();
    let start = root.path().to_path_buf();
    // The test context lives for the whole test.
    let cx: &'static mut TestAppContext = Box::leak(Box::new(TestAppContext::single()));
    let (view, cx) =
        cx.add_window_view(move |window, cx| Qurir::new(Some(start), Settings::default(), None, Session::default(), window, cx));
    (root, view, cx)
}

fn run(view: &gpui::Entity<Qurir>, cx: &mut gpui::VisualTestContext, line: &str) {
    let line = line.to_string();
    cx.update(|window, cx| view.update(cx, |q, cx| q.run_command(&line, window, cx)));
}

#[test]
fn tabs_like_a_browser() {
    let (_root, view, cx) = plain_window("tabs");
    for id in ["users/list", "users/create"] {
        run(&view, cx, &format!("new {id}"));
        run(&view, cx, "w");
    }
    view.update(cx, |q, _| q.open_in_tab(Some("users/list".into())));
    let state = |cx: &mut gpui::VisualTestContext| view.read_with(cx, |q, _| (q.tabs.len(), q.current.clone()));
    assert_eq!(state(cx), (2, Some("users/list".into())));

    // `:new` opened each in its own tab; opening one again just switches.
    cx.simulate_keystrokes("ctrl-2");
    assert_eq!(state(cx), (2, Some("users/create".into())));
    // An unsaved edit survives switching away and back.
    view.update(cx, |q, _| q.body.editor.set_text("{\"draft\": true}"));
    cx.simulate_keystrokes("ctrl-tab");
    assert_eq!(state(cx), (2, Some("users/list".into())));
    cx.simulate_keystrokes("ctrl-shift-tab");
    view.read_with(cx, |q, _| assert_eq!(q.body.text(), "{\"draft\": true}"));

    // Closing an unsaved tab asks once; then it goes, and Ctrl-Shift-T brings it back.
    cx.simulate_keystrokes("ctrl-w");
    assert_eq!(state(cx).0, 2, "first Ctrl-W only warns");
    cx.simulate_keystrokes("ctrl-w");
    assert_eq!(state(cx), (1, Some("users/list".into())));
    cx.simulate_keystrokes("ctrl-shift-t");
    assert_eq!(state(cx), (2, Some("users/create".into())));
    view.read_with(cx, |q, _| {
        assert_eq!(q.body.text(), "{\"draft\": true}", "with the edits it was closed with");
        assert!(q.is_dirty(), "still unsaved");
    });

    // Ctrl-T: a blank one, URL focused. Renaming follows into open tabs.
    cx.simulate_keystrokes("ctrl-t");
    view.read_with(cx, |q, _| assert_eq!((q.tabs.len(), q.current.clone(), q.pane), (3, None, Pane::Url)));
    run(&view, cx, "rename users/list people/list");
    view.read_with(cx, |q, _| assert!(q.tabs.iter().any(|t| t.id.as_deref() == Some("people/list"))));

    // Dragging a request onto another folder's request: moved there, before it.
    view.update(cx, |q, _| q.drop_request("people/list", "users", Some("users/create")));
    view.read_with(cx, |q, _| {
        let ids: Vec<_> = q.workspace.requests.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["users/list", "users/create"]);
        assert!(q.tabs.iter().any(|t| t.id.as_deref() == Some("users/list")), "its tab follows");
    });

    // Ctrl-= / Ctrl-0: text size; F2 starts a rename.
    let default = Settings::default().editor_font_size;
    cx.simulate_keystrokes("ctrl-= ctrl-=");
    view.read_with(cx, |q, _| assert_eq!(q.settings.editor_font_size, default + 2.));
    cx.simulate_keystrokes("ctrl-0");
    view.read_with(cx, |q, _| assert_eq!(q.settings.editor_font_size, default));
    cx.simulate_keystrokes("ctrl-1 f2");
    view.read_with(cx, |q, _| assert!(q.command.is_some(), "F2 opens :rename"));
    cx.simulate_keystrokes("escape");

    // Memory stays bounded: past the limit the oldest clean tab closes.
    for i in 0..tabs::MAX_TABS + 5 {
        run(&view, cx, &format!("new many/r{i}"));
        run(&view, cx, "w");
        view.update(cx, |q, _| q.open_in_tab(Some(format!("many/r{i}"))));
    }
    view.read_with(cx, |q, _| assert_eq!(q.tabs.len(), tabs::MAX_TABS));
}

#[test]
fn find_replace_tables_and_auth() {
    let (_root, view, cx) = plain_window("edit");
    run(&view, cx, "new api/thing");

    // Ctrl-H in the body: find "alpha", replace one, then all.
    view.update(cx, |q, _| {
        q.move_pane(Pane::Request);
        q.request_tab = RequestTab::Body;
        q.body.editor.set_text("alpha beta alpha alpha");
    });
    cx.simulate_keystrokes("ctrl-h");
    cx.simulate_input("alpha");
    cx.simulate_keystrokes("tab");
    cx.simulate_input("x");
    cx.simulate_keystrokes("enter");
    view.read_with(cx, |q, _| assert_eq!(q.body.text().matches('x').count(), 1, "one replaced: {}", q.body.text()));
    view.update(cx, |q, _| q.replace_all());
    view.read_with(cx, |q, _| assert_eq!(q.body.text(), "x beta x x"));
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |q, _| assert!(q.find.is_none()));
    cx.simulate_keystrokes("ctrl-z");
    view.read_with(cx, |q, _| assert_eq!(q.body.text().matches("alpha").count(), 2, "replace all is one undo"));

    // Headers as a table: Tab goes name → value → a new row.
    view.update(cx, |q, _| {
        q.request_tab = RequestTab::Headers;
        q.headers.editor.set_text("");
    });
    cx.simulate_input("Accept");
    cx.simulate_keystrokes("tab");
    cx.simulate_input("application/json");
    cx.simulate_keystrokes("tab");
    cx.simulate_input("X-Trace");
    cx.simulate_keystrokes("tab");
    cx.simulate_input("1");
    view.read_with(cx, |q, _| {
        assert!(q.headers.table.is_some());
        assert_eq!(q.headers.text(), "Accept: application/json\nX-Trace: 1");
    });
    // The checkbox switches a row off (kept, not sent); the X removes it.
    view.update(cx, |q, _| q.headers.toggle_row(1));
    view.read_with(cx, |q, _| assert_eq!(q.headers.text(), "Accept: application/json\n# X-Trace: 1"));
    view.update(cx, |q, _| q.headers.editor.remove_line(1));
    view.read_with(cx, |q, _| assert_eq!(q.headers.text(), "Accept: application/json"));
    // Bulk edit: the same text, no table.
    run(&view, cx, "table off");
    view.read_with(cx, |q, _| assert!(q.headers.table.is_none() && !q.settings.kv_table));
    run(&view, cx, "table on");

    // Auth: pick bearer, type the token, save, and it comes back.
    run(&view, cx, "auth bearer");
    cx.simulate_input("{{token}}");
    view.read_with(cx, |q, _| {
        assert_eq!(q.request_tab, RequestTab::Auth);
        assert_eq!(q.auth.text(), "token: {{token}}");
    });
    run(&view, cx, "w");
    view.update(cx, |q, _| {
        q.open_request(None);
        q.open_request(Some("api/thing".into()));
    });
    view.read_with(cx, |q, _| assert_eq!((q.auth_kind.as_str(), q.auth.text()), ("bearer", "token: {{token}}".to_string())));
    run(&view, cx, "auth none");
    view.read_with(cx, |q, _| assert_eq!((q.auth_kind.as_str(), q.auth.text()), ("none", String::new())));
}

#[test]
fn set_as_variable_and_overlays() {
    let (_root, view, cx) = plain_window("vars");
    run(&view, cx, "env new dev");
    cx.simulate_keystrokes("ctrl-s escape");

    // Right-click a value in the response → Set as variable → a name → kept.
    view.update(cx, |q, _| {
        q.move_pane(Pane::Response);
        q.response.editor.set_text("{\"data\": {\"accessToken\": \"tok-9\"}}");
        q.response.editor.set_cursor(qurir_vim::Pos::new(0, 28));
        q.set_as_variable();
    });
    view.read_with(cx, |q, _| assert!(q.command.is_some(), "asks for a name"));
    cx.simulate_keystrokes("enter");
    view.read_with(cx, |q, _| {
        assert_eq!(q.vars.get("accessToken").map(String::as_str), Some("tok-9"), "named after the key: {:?}", q.note);
        let env = q.workspace.environment("dev").unwrap();
        assert!(env.file.variables.iter().any(|v| v.name == "accessToken"), "saved in the environment");
    });

    // Ctrl-/ and the cookie list open and close; the quick look shows the variable.
    cx.simulate_keystrokes("ctrl-/");
    view.read_with(cx, |q, _| assert!(matches!(q.overlay, Some(overlays::Overlay::Shortcuts))));
    cx.simulate_keystrokes("ctrl-/");
    view.read_with(cx, |q, _| assert!(q.overlay.is_none()));
    run(&view, cx, "cookies");
    view.read_with(cx, |q, _| assert!(matches!(q.overlay, Some(overlays::Overlay::Cookies)) && q.current_cookies().is_empty()));
    cx.simulate_keystrokes("escape");
    view.update(cx, |q, _| q.toggle_overlay(overlays::Overlay::QuickLook(gpui::point(px(10.), px(10.)))));
    cx.run_until_parked();
    view.read_with(cx, |q, _| assert!(q.overlay.is_some()));
}

#[test]
fn help_settings_themes_and_command_suggestions() {
    let (_root, view, cx) = plain_window("help");

    // :help opens the help window (all keys and commands), Esc closes it.
    run(&view, cx, "help");
    view.read_with(cx, |q, _| assert!(matches!(q.overlay, Some(overlays::Overlay::Shortcuts))));
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |q, _| assert!(q.overlay.is_none()));

    // A fixed look has one theme row, and its picker lists only that kind.
    view.update(cx, |q, _| q.settings.theme_mode = ThemeMode::Dark);
    let rows = |cx: &mut gpui::VisualTestContext| view.read_with(cx, |q, _| settings_view::rows(&q.settings));
    assert!(!rows(cx).contains(&settings_view::Row::LightTheme));
    cx.update(|window, cx| {
        view.update(cx, |q, cx| {
            q.settings_row = Some(1);
            q.change_setting(1, true, window, cx);
        })
    });
    view.read_with(cx, |q, _| {
        let picker = q.picker.as_ref().expect("theme picker");
        let dark: Vec<_> = q.palettes.iter().filter(|p| p.appearance == Appearance::Dark).map(|p| p.name.clone()).collect();
        assert!(picker.visible().all(|(item, ..)| dark.contains(&item.value)), "dark themes only");
    });
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |q, _| assert!(q.theme_only.is_none()));
    // Following Windows: a theme for each.
    view.update(cx, |q, _| q.settings.theme_mode = ThemeMode::System);
    assert!(rows(cx).contains(&settings_view::Row::LightTheme) && rows(cx).contains(&settings_view::Row::DarkTheme));
    view.update(cx, |q, _| q.settings_row = None);

    // Typing after ':' suggests commands, with nothing typed for you. (Vim
    // is off here, so ':' would be text: open it as the palette does.)
    view.update(cx, |q, _| q.open_command_line(""));
    cx.simulate_input("ta");
    view.read_with(cx, |q, _| {
        assert_eq!(q.command.as_ref().map(|c| c.text().to_string()).as_deref(), Some("ta"));
        assert!(q.command_hints.iter().any(|h| h == "table") && q.command_hints.iter().any(|h| h == "tabnew"), "{:?}", q.command_hints);
        assert!(q.command_hints.len() <= MAX_COMMAND_HINTS);
    });
    cx.simulate_input("bn");
    view.read_with(cx, |q, _| assert_eq!(q.command_hints.first().map(String::as_str), Some("tabnew")));
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |q, _| assert!(q.command.is_none() && q.command_hints.is_empty()));
}

#[test]
fn tabs_can_all_close_and_new_tab_always_opens_one() {
    let (_root, view, cx) = plain_window("tabs-empty");
    let count = |cx: &mut gpui::VisualTestContext| view.read_with(cx, |q, _| q.tabs.len());
    let start = count(cx);
    // Ctrl-T on an untouched blank tab still opens another.
    cx.simulate_keystrokes("ctrl-t");
    cx.simulate_keystrokes("ctrl-t");
    assert_eq!(count(cx), start + 2);
    // Every tab can close, leaving none.
    for _ in 0..start + 2 {
        cx.simulate_keystrokes("ctrl-w");
    }
    view.read_with(cx, |q, _| assert!(q.tabs.is_empty() && q.current.is_none()));
    cx.run_until_parked();
    // Typing goes nowhere, sending says why; Ctrl-T brings a tab back.
    cx.simulate_input("abc");
    cx.simulate_keystrokes("ctrl-enter");
    view.read_with(cx, |q, _| assert!(q.tabs.is_empty() && q.in_flight.is_empty()));
    cx.simulate_keystrokes("ctrl-shift-t");
    assert_eq!(count(cx), 1, "reopened");
    cx.simulate_keystrokes("ctrl-w");
    cx.simulate_keystrokes("ctrl-t");
    view.read_with(cx, |q, _| assert_eq!((q.tabs.len(), q.pane), (1, Pane::Url)));
}

#[test]
fn environments_have_colours_and_panes_resize() {
    let (_root, view, cx) = plain_window("env-colour");
    run(&view, cx, "env new prod");
    cx.simulate_keystrokes("escape");
    run(&view, cx, "envcolor red");
    view.read_with(cx, |q, _| {
        assert_eq!(q.workspace.environment("prod").and_then(|e| e.file.color.clone()).as_deref(), Some("red"));
        assert_eq!(q.env_color(), Some(q.theme.error));
    });
    // Kept on disk.
    view.update(cx, |q, _| {
        let back = Workspace::load(&q.workspace.root).unwrap();
        assert_eq!(back.environment("prod").and_then(|e| e.file.color.clone()).as_deref(), Some("red"));
    });
    run(&view, cx, "envcolor none");
    view.read_with(cx, |q, _| assert_eq!(q.env_color(), None));

    // Dragged sizes are kept with the session.
    view.update(cx, |q, _| {
        q.sidebar_width = 333.;
        q.request_share = 0.35;
    });
    cx.run_until_parked();
    cx.update(|window, cx| view.update(cx, |q, _| q.save_session(window)));
    let session = crate::session::Session::load();
    assert_eq!((session.sidebar_width, session.request_share), (333., 0.35));
}

#[test]
fn body_none_clears_body_without_typing_vim_keys_in_plain_mode() {
    let (_root, view, cx) = plain_window("body-none-plain");
    view.update(cx, |q, _| {
        q.body.editor.set_text(r#"{"hello":"world"}"#);
    });
    run(&view, cx, "body none");
    view.read_with(cx, |q, _| {
        assert_eq!(q.body.text(), "", "plain mode must clear body, never type ggdG");
        assert_eq!(q.body_kind.as_deref(), Some("none"));
    });
}

#[test]
fn opening_parent_folder_discovers_child_workspaces_without_polluting() {
    let (_root, view, cx) = plain_window("discover-parent");
    let parent = tempfile::tempdir().unwrap();
    let child_a = parent.path().join("service-a");
    let child_b = parent.path().join("service-b");
    Workspace::create(&child_a, "Service A").unwrap();
    Workspace::create(&child_b, "Service B").unwrap();

    let msg = view.update(cx, |q, _| q.use_browsed(dialogs::Browse::Workspace, &[parent.path().to_path_buf()])).unwrap();
    assert!(msg.contains("Found 2 workspaces"), "{msg}");
    assert!(!parent.path().join("opencollection.yml").exists(), "parent folder must never be polluted");
    assert!(!parent.path().join("requests").exists(), "parent folder must never be polluted");
    view.read_with(cx, |q, _| {
        assert_eq!(q.picker.as_ref().map(|p| p.kind), Some(PickerKind::Workspace));
        assert!(q.settings.recent_workspaces.contains(&child_a));
        assert!(q.settings.recent_workspaces.contains(&child_b));
    });
}

#[test]
fn slow_send_routes_response_to_origin_tab_and_populates_sent_tab() {
    let server = TestServer::start();
    let (_root, view, cx) = plain_window("tab-send-isolation");
    view.update(cx, |q, cx| {
        q.url.editor.set_text(&format!("{}/slow", server.addr));
        q.send(cx);
        // Immediately switch to a fresh tab before the slow server answers.
        q.open_in_tab(None);
    });
    assert_eq!(view.read_with(cx, |q, _| q.active_tab), 1);

    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        cx.run_until_parked();
        if view.read_with(cx, |q, _| q.in_flight.is_empty()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    // Tab 2 must remain clean.
    view.read_with(cx, |q, _| {
        assert!(q.in_flight.is_empty());
        assert_eq!(q.response.text(), "", "response from tab 1 must not overwrite tab 2");
        assert!(q.status_line.is_none());
    });
    // Switching back to Tab 1 shows its response, Sent tab, and Raw toggle.
    view.update(cx, |q, _| q.switch_tab(0));
    view.read_with(cx, |q, _| {
        assert!(q.response.text().contains("\"slow\": true"), "origin tab received response: {}", q.response.text());
        assert!(q.response_sent.text().contains("/slow"), "Sent tab recorded resolved URL: {}", q.response_sent.text());
    });
    run(&view, cx, "raw");
    view.read_with(cx, |q, _| {
        assert!(q.response_raw);
        assert_eq!(q.response.text(), r#"{"slow":true}"#);
    });
}

#[test]
fn sidebar_tree_nests_folders_and_preserves_scroll_position() {
    let (_root, view, cx) = plain_window("sidebar-tree");
    view.update(cx, |q, _| {
        let ws = Arc::make_mut(&mut q.workspace);
        for i in 0..35 {
            let id = format!("alpha/sub/req-{i:02}");
            let file = ItemFile {
                info: Info { name: format!("Req {i:02}"), kind: "http".into(), ..Default::default() },
                http: Some(HttpSpec::default()),
                ..Default::default()
            };
            ws.save_request(&id, file).unwrap();
        }
        let rows = q.sidebar_rows();
        assert!(matches!(&rows[0], SidebarRow::Folder { path, depth: 0, .. } if path == "alpha"));
        assert!(matches!(&rows[1], SidebarRow::Folder { path, depth: 1, .. } if path == "alpha/sub"));
        assert!(matches!(&rows[2], SidebarRow::Request { depth: 2, .. }));

        // Collapsing the parent folder hides both child folder and all requests beneath it.
        q.collapsed.insert("alpha".into());
        let collapsed = q.sidebar_rows();
        assert_eq!(collapsed.len(), 1);
        q.collapsed.clear();

        // Wheel-scrolling disables follow-selection so sidebar_top does not snap back to 0.
        q.sidebar_follow_selection = false;
        q.sidebar_top = 15;
    });
    cx.run_until_parked();
    view.read_with(cx, |q, _| assert_eq!(q.sidebar_top, 15));
}
