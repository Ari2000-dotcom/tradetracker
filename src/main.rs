//! Nifty Desk: option chain, positions, Nifty with every trade on it, and the delta of all positions. Kotak Neo.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod chart;
mod demo;
mod draw;
mod engine;
mod feed;
mod greeks;
mod kotak;
mod model;
mod past;
mod store;
mod theme;
mod time;
mod view;

use draw::{Al, Pen, St};
use engine::{Cmd, Desk};
use gpui::{
    App, AppContext, Bounds, Context, CursorStyle, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, ParentElement, PathPromptOptions, Pixels, Point, Render, ScrollEvent, StatefulInteractiveElement,
    Styled, TaskExt, TitlebarOptions, Window, WindowBounds, WindowControlArea, WindowOptions, canvas, div, px, size,
};
use model::{Link, Model};
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, mpsc::Sender},
    time::Duration,
};
use theme::theme;
use view::{Hit, Ui};

/// Height of our own title bar.
const BAR: f32 = 36.;

struct Screen {
    desk: Arc<Desk>,
    ui: Rc<RefCell<Ui>>,
    /// Where the drawn area begins in the window.
    origin: Rc<Cell<Point<Pixels>>>,
    /// None with --demo.
    ask: Option<Sender<Cmd>>,
    /// Where the look is kept; None with --demo.
    home: Option<PathBuf>,
    /// The folder of the app, which holds "data".
    folder: PathBuf,
    hot: Option<u8>,
}

impl Screen {
    fn keep_look(&self) {
        if let Some(h) = &self.home {
            theme::save(h, &self.ui.borrow().split);
        }
    }
    /// Reads an orders sheet and shows its newest day.
    fn open_sheet(&self, file: &Path) {
        let sheet = std::fs::read(file).map_err(|e| e.to_string()).and_then(|b| past::Sheet::read(&b));
        match sheet {
            Ok(s) => {
                self.desk.change(|m| m.sheet = Some(Arc::new(s)));
                self.show_day(0);
            }
            Err(e) => self.desk.change(|m| m.note = e),
        }
    }
    fn show_day(&self, i: usize) {
        let (day, demo) = {
            let m = self.desk.read();
            (m.sheet.as_ref().and_then(|s| s.days.get(i).copied()), m.demo)
        };
        let Some(d) = day else { return };
        let kept = store::Store::new(&self.folder).candles(d.index.name, d.day);
        if !kept.is_empty() {
            if let Err(e) = engine::show(&self.desk, d, kept) {
                self.desk.change(|m| m.note = e);
            }
            return;
        }
        let words = format!("{} prices of {}", d.index.name, time::short(d.day));
        let note = match &self.ask {
            // During a login it waits its turn.
            Some(a) if !demo && a.send(Cmd::Past(d)).is_ok() => format!("Reading {words} from Kotak"),
            _ => format!("Log in to Kotak first, to get the {words}"),
        };
        self.desk.change(|m| m.note = note);
    }
    fn local(&self, p: Point<Pixels>) -> (f32, f32) {
        let o = self.origin.get();
        (f32::from(p.x - o.x), f32::from(p.y - o.y))
    }
    fn title_bar(&self, w: &Window, cx: &Context<Self>) -> impl IntoElement + use<> {
        let t = theme();
        let (big, live) = (w.is_maximized(), w.is_window_active());
        let button = |i: u8, id: &'static str, area: WindowControlArea| {
            let hot = self.hot == Some(i);
            let ink = if hot || live { t.text } else { t.dim };
            let sign = canvas(
                |_, _, _| {},
                move |b, _, w, cx| {
                    let mut p = Pen { w, cx, o: b.origin };
                    let (x, y, clear) = (18., 13., ink.opacity(0.));
                    match i {
                        0 => p.rect([x, y + 5., 10., 1.], ink),
                        1 if big => {
                            p.frame([x, y + 2., 8., 8.], 1., 1., clear, ink);
                            p.line(
                                [(x + 2., y + 0.5), (x + 9.5, y + 0.5), (x + 9.5, y + 8.)].into_iter().map(Some),
                                1.,
                                ink,
                            );
                        }
                        1 => p.frame([x, y, 10., 10.], 1., 1., clear, ink),
                        _ => {
                            p.line([(x, y), (x + 10., y + 10.)].into_iter().map(Some), 1.2, ink);
                            p.line([(x + 10., y), (x, y + 10.)].into_iter().map(Some), 1.2, ink);
                        }
                    }
                },
            );
            let back = if i == 2 { t.down } else { t.raise };
            let base = div().id(id).w(px(46.)).h_full().window_control_area(area);
            let base = if hot { base.bg(back) } else { base };
            base.on_hover(cx.listener(move |this, on: &bool, _, cx| {
                if *on {
                    this.hot = Some(i);
                } else if this.hot == Some(i) {
                    this.hot = None;
                }
                cx.notify();
            }))
            .child(sign.size_full())
        };
        let (desk, ui) = (self.desk.clone(), self.ui.clone());
        let name = canvas(
            |_, _, _| {},
            move |b, _, w, cx| {
                let t = theme();
                let m = desk.read();
                let mut p = Pen { w, cx, o: b.origin };
                let mut x = 16.;
                x += p.text("Nifty Desk", x, 0., BAR, St(14., 600., t.text), Al::L) + 12.;
                let past = m.past.as_ref().map(|d| d.title(ui.borrow().cross));
                if let Some(s) = past.or(m.demo.then(|| "Demo: made-up prices and trades".into())) {
                    let w = p.width(&s, St(13., 600., t.on)) + 16.;
                    p.round([x, 8., w, 20.], 4., t.gold);
                    p.text(&s, x + 8., 8., 20., St(13., 600., t.on), Al::L);
                    x += w + 12.;
                }
                let room = f32::from(b.size.width) - x - 8.;
                p.clip([x, 0., room, BAR], |p| {
                    p.text(&m.note, x, 0., BAR, St(13., 400., t.mid), Al::L);
                });
            },
        );
        let desk = self.desk.clone();
        let links = canvas(
            |_, _, _| {},
            move |b, _, w, cx| {
                let t = theme();
                let m = desk.read();
                let mut p = Pen { w, cx, o: b.origin };
                let mut x = f32::from(b.size.width) - 14.;
                for i in [2, 1, 0] {
                    let (c, word) = match m.links[i] {
                        Link::On => (t.up, ""),
                        Link::Trying => (t.gold, " connecting"),
                        Link::Failed => (t.down, " down"),
                        Link::Off => (t.dim, " off"),
                    };
                    let s = format!("{}{word}", ["Login", "Prices", "Orders"][i]);
                    x -= p.text(&s, x, 0., BAR, St(13., 400., t.mid), Al::R) + 10.;
                    p.dot(x, BAR / 2., 3.5, c);
                    x -= 18.;
                }
            },
        );
        div()
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .h(px(BAR))
            .flex()
            .bg(t.pane)
            .child(
                div().id("name").flex_1().h_full().window_control_area(WindowControlArea::Drag).child(name.size_full()),
            )
            .child(
                div()
                    .id("links")
                    .w(px(330.))
                    .h_full()
                    .cursor(CursorStyle::PointingHand)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, _| {
                            if let Some(a) = &this.ask {
                                let _ = a.send(Cmd::Retry);
                            }
                        }),
                    )
                    .child(links.size_full()),
            )
            .child(button(0, "minimise", WindowControlArea::Min))
            .child(button(1, "maximise", WindowControlArea::Max))
            .child(button(2, "close", WindowControlArea::Close))
    }
}

impl Render for Screen {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (desk, ui, origin) = (self.desk.clone(), self.ui.clone(), self.origin.clone());
        let paint = canvas(
            |_, _, _| {},
            move |b, _, w, cx| {
                origin.set(b.origin);
                let mut p = Pen { w, cx, o: b.origin };
                view::draw(&mut p, &mut ui.borrow_mut(), &desk.read(), b.size.width.into(), b.size.height.into());
            },
        );
        let ui = self.ui.borrow();
        let hand = ui.mouse.and_then(|m| ui.find(m)).is_some_and(|h| !matches!(h, Hit::Leg(..) | Hit::Stay));
        let cursor = match ui.grip() {
            Some(0) => CursorStyle::ResizeUpDown,
            Some(_) => CursorStyle::ResizeLeftRight,
            None if hand => CursorStyle::PointingHand,
            None => CursorStyle::Arrow,
        };
        drop(ui);
        div().size_full().relative().bg(theme().canvas).child(self.title_bar(w, cx)).child(
            div()
                .id("body")
                .absolute()
                .top(px(BAR))
                .left_0()
                .right_0()
                .bottom_0()
                .cursor(cursor)
                .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                    let at = this.local(e.position);
                    let left = e.pressed_button != Some(MouseButton::Left) && this.ui.borrow_mut().release();
                    this.ui.borrow_mut().moved(&this.desk.read(), at);
                    if left {
                        this.keep_look();
                    }
                    cx.notify();
                }))
                .on_hover(cx.listener(|this, on: &bool, _, cx| {
                    if !on {
                        this.ui.borrow_mut().mouse = None;
                        cx.notify();
                    }
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, e: &MouseDownEvent, _, cx| {
                        let at = this.local(e.position);
                        let hit = this.ui.borrow_mut().click(&this.desk.read(), at, e.click_count > 1);
                        if let Some(Hit::Expiry(d)) = hit {
                            let (demo, past) = {
                                let m = this.desk.read();
                                (m.demo, m.past.is_some())
                            };
                            if past {
                                // Chosen by the screen itself.
                            } else if demo {
                                this.desk.change(|m| {
                                    m.expiry = d;
                                    demo::chain(m);
                                });
                            } else if let Some(a) = &this.ask {
                                let _ = a.send(Cmd::Expiry(d));
                            }
                        }
                        match hit {
                            Some(Hit::Sheet) => {
                                let ask = cx.prompt_for_paths(PathPromptOptions {
                                    files: true,
                                    directories: false,
                                    multiple: false,
                                    prompt: Some("Open orders sheet".into()),
                                });
                                cx.spawn(async move |this, cx| {
                                    if let Ok(Ok(Some(files))) = ask.await
                                        && let Some(f) = files.first()
                                    {
                                        let _ = this.update(cx, |this, cx| {
                                            this.open_sheet(f);
                                            cx.notify();
                                        });
                                    }
                                })
                                .detach();
                            }
                            Some(Hit::Day(i)) => this.show_day(i),
                            Some(Hit::Live) => this.desk.change(|m| m.past = None),
                            _ => {}
                        }
                        if let Some(Hit::Colours(_) | Hit::Candles(_)) = hit {
                            this.keep_look();
                        }
                        cx.notify();
                    }),
                )
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        let done = this.ui.borrow_mut().release();
                        if done {
                            this.keep_look();
                            cx.notify();
                        }
                    }),
                )
                .on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| {
                    let (at, by) = (this.local(e.position), f32::from(e.delta.pixel_delta(px(27.)).y));
                    this.ui.borrow_mut().wheel(&this.desk.read(), at, by);
                    cx.notify();
                }))
                .child(paint.size_full()),
        )
    }
}

/// The folder with .env: next to the app, or above it while building.
fn home() -> PathBuf {
    let exe = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.to_path_buf()));
    let here = std::env::current_dir().ok();
    let mut all: Vec<PathBuf> = exe.iter().flat_map(|d| d.ancestors().take(4)).map(PathBuf::from).collect();
    all.extend(here);
    all.iter().find(|d| d.join(".env").is_file()).cloned().or(exe).unwrap_or_else(|| ".".into())
}

fn main() {
    // --demo: made-up data even with a .env. --size W H. --behind: open without taking the focus.
    let args: Vec<String> = std::env::args().collect();
    let has = |n: &str| args.iter().any(|a| a == n);
    let number = |n: usize| args.get(args.iter().position(|a| a == "--size")? + n)?.parse::<f32>().ok();
    let want = size(px(number(1).unwrap_or(1600.)), px(number(2).unwrap_or(920.)));
    let behind = has("--behind");

    // The sockets take their encryption from here.
    let _ = kotak::crypto().install_default();
    let home = home();
    let only_demo = has("--demo");
    // Until the login details are there, the made-up day shows what the desk looks like.
    let (desk, news) = if !only_demo && matches!(kotak::Config::read(&home), Ok(Some(_))) {
        Desk::new(Model::default())
    } else {
        let mut m = demo::model();
        if !only_demo {
            m.note = "Click Login to connect to Kotak".into();
        }
        let (desk, news) = Desk::new(m);
        demo::start(desk.clone());
        (desk, news)
    };
    let mut ui = Ui::default();
    if !only_demo {
        theme::load(&home, &mut ui.split);
    }
    // To look at a colour set without choosing it: --colours 0 to 11.
    if let Some(i) = args.iter().position(|a| a == "--colours").and_then(|i| args.get(i + 1)?.parse().ok()) {
        theme::choose(i);
    }
    // Opens an orders sheet right away: --sheet FILE.
    let first = args.iter().position(|a| a == "--sheet").and_then(|i| args.get(i + 1)).map(PathBuf::from);
    let folder = home.clone();
    let keep = (!only_demo).then(|| home.clone());
    let ask = (!only_demo).then(|| {
        let (ask, cmds) = std::sync::mpsc::channel();
        engine::start(desk.clone(), home, ask.clone(), cmds);
        ask
    });

    gpui_platform::application().run(move |cx: &mut App| {
        let fonts = [
            &include_bytes!("../assets/HankenGrotesk-Regular.ttf")[..],
            include_bytes!("../assets/HankenGrotesk-Medium.ttf"),
            include_bytes!("../assets/HankenGrotesk-SemiBold.ttf"),
        ];
        if let Err(e) = cx.text_system().add_fonts(fonts.map(std::borrow::Cow::Borrowed).to_vec()) {
            eprintln!("The font could not be loaded: {e}");
        }
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, want, cx))),
            titlebar: Some(TitlebarOptions {
                title: Some("Nifty Desk".into()),
                appears_transparent: true,
                ..Default::default()
            }),
            focus: !behind,
            window_min_size: Some(size(px(1080.), px(640.))),
            ..Default::default()
        };
        cx.open_window(options, move |w, cx| {
            cx.new(|cx| {
                cx.observe_window_activation(w, |_, _, cx| cx.notify()).detach();
                cx.spawn(async move |this: gpui::WeakEntity<Screen>, cx| {
                    while news.recv().await.is_ok() {
                        if this.update(cx, |_, cx| cx.notify()).is_err() {
                            break;
                        }
                        // Prices come far faster than anyone can read: 20 drawings a second are enough.
                        cx.background_executor().timer(Duration::from_millis(50)).await;
                    }
                })
                .detach();
                let ui = Rc::new(RefCell::new(ui));
                let screen = Screen { desk, ui, origin: Rc::default(), ask, home: keep, folder, hot: None };
                if let Some(f) = first {
                    screen.open_sheet(&f);
                }
                screen
            })
        })
        .detach_and_log_err(cx);
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        if !behind {
            cx.activate(true);
        }
    });
}
