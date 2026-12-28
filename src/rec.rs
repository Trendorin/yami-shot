// Запись экрана: процесс-запись. Пульт, рамка и отсчёт — крошечные поверхности вокруг области, захват —
// своя нить (cap.rs). Окно просыпается два раза в секунду ради таймера, на паузе — ни разу.
//
//   yami-shot record --at МОНИТОР X Y W H     записать область (её выбирает оверлей)
//   yami-shot record stop | pause | cancel    пульт с клавиатуры: сигналы идущей записи

use crate::cap::{self, Ctl, Done, Note, Plan, CANCEL, STOP};
use crate::enc::Fmt;
use crate::i18n::tr;
use crate::recui::{self, Act, Stage, View};
use calloop::channel::{self, Sender};
use calloop::timer::{TimeoutAction, Timer};
use calloop::{EventLoop, LoopHandle};
use calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, Region},
    delegate_compositor, delegate_layer, delegate_output, delegate_pointer, delegate_registry, delegate_seat, delegate_shm,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        pointer::{cursor_shape::CursorShapeManager, PointerEvent, PointerEventKind, PointerHandler},
        Capability, SeatHandler, SeatState,
    },
    shell::{
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure},
        WaylandSurface,
    },
    shm::{slot::SlotPool, Shm, ShmHandler},
};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use wayland_client::{
    globals::registry_queue_init,
    protocol::{wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
    Connection, Dispatch, QueueHandle,
};
use wayland_protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1};
use wayland_protocols::wp::fractional_scale::v1::client::{wp_fractional_scale_manager_v1 as frac_mgr, wp_fractional_scale_v1 as frac};
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};
use yami_px::font::Fonts;
use yami_px::gfx::{Canvas, R};
use yami_px::icons::Icons;
use yami_px::look::Look;
use yami_px::ui::{Cur, Zone};

/// половина секунды: шаг таймера и точки
const BEAT: Duration = Duration::from_millis(500);
/// пульт показывает готовый файл и уходит
const SHOWN: Duration = Duration::from_millis(1600);
const APPEAR: f32 = 180.0;

pub const SIGNALS: [i32; 5] = [libc::SIGTERM, libc::SIGINT, libc::SIGHUP, libc::SIGUSR1, libc::SIGUSR2];

enum Msg {
    Note(Note),
    Signal(i32),
    /// нить (уведомление, буфер обмена) закончила
    Finished,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Pill,
    Edge,
    Count,
}

struct Surf {
    id: u32,
    kind: Kind,
    layer: LayerSurface,
    w: i32,
    h: i32,
    scale: f64,
    hidpi: Option<(frac::WpFractionalScaleV1, wp_viewport::WpViewport)>,
    pool: Option<SlotPool>,
    zones: Vec<Zone<Act>>,
    ready: bool,
    dirty: bool,
    waiting: bool,
    anim: bool,
}

impl Drop for Surf {
    fn drop(&mut self) {
        if let Some((f, v)) = self.hidpi.take() {
            f.destroy();
            v.destroy();
        }
    }
}

/// время записи без пауз
#[derive(Default)]
struct Watch {
    start: Option<Instant>,
    wall: u64,
    lost: Duration,
    since: Option<Instant>,
}

impl Watch {
    fn secs(&self) -> u64 {
        self.start.map_or(0, |s| self.since.unwrap_or_else(Instant::now).duration_since(s).saturating_sub(self.lost).as_secs())
    }
}

struct App {
    conn: Connection,
    qh: QueueHandle<App>,
    handle: LoopHandle<'static, App>,
    registry: RegistryState,
    seat: SeatState,
    outputs: OutputState,
    compositor: CompositorState,
    shm: Shm,
    layer_shell: LayerShell,
    frac: Option<(frac_mgr::WpFractionalScaleManagerV1, wp_viewporter::WpViewporter)>,
    cursor_mgr: Option<CursorShapeManager>,
    cursor_dev: Option<WpCursorShapeDeviceV1>,
    cursor_now: Option<Shape>,
    serial: u32,
    pointer: Option<wl_pointer::WlPointer>,
    surfs: Vec<Surf>,
    next: u32,
    ptr: Option<(u32, f64, f64)>,
    press: Option<(u32, Act)>,
    fonts: Fonts,
    icons: Icons,
    look: Look,
    tx: Sender<Msg>,
    ctl: Arc<Ctl>,
    plan: Plan,
    /// область в точках монитора и его размер
    area: R,
    view: View,
    watch: Watch,
    t0: Instant,
    /// осталось секунд отсчёта и когда показана цифра; None — отсчёта нет или он кончился
    left: Option<(u32, Instant)>,
    /// отсчёт стёрт с экрана, запись вот-вот начнётся
    going: bool,
    beating: bool,
    /// пульт уходит
    fade: Option<Instant>,
    pending: u32,
    over: bool,
    code: i32,
    lock: Option<std::fs::File>,
}

// ── состояние для бара ─────────────────────────────────────────────────────
fn state_file() -> Option<PathBuf> {
    yami_px::paths::runtime_dir().map(|d| d.join("yami-shot-rec"))
}

fn unix_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// сказать шеллу, что запись началась, встала или кончилась: файл в рантайме и строка в его сокет.
/// Шелл файл не опрашивает; нет шелла — ничего не случится
fn tell(json: Option<serde_json::Value>) {
    let Some(p) = state_file() else { return };
    match json {
        Some(v) => drop(yami_px::paths::write_atomic(&p, &v.to_string())),
        None => {
            // файл мог уже занять новый процесс: эта запись дописывается, а та началась
            let own = yami_px::paths::read_capped_nofollow(&p, 4096).and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()).is_none_or(|v| v["pid"].as_u64() == Some(std::process::id() as u64));
            if own {
                let _ = std::fs::remove_file(&p);
            }
        }
    }
    use std::io::Write;
    if let Ok(mut s) = std::os::unix::net::UnixStream::connect(p.with_file_name("yami-shell.sock")) {
        let _ = s.set_write_timeout(Some(Duration::from_millis(200)));
        let _ = s.write_all(b"recording\n");
    }
}

/// сигналы — до первой нити: маску наследуют все, забирает их одна нить (Rust снимает маску с детей сам)
fn signals(tx: Sender<Msg>) {
    // SAFETY: набор на стеке, заполняется до использования; sigwait живёт в своей нити до конца процесса
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        for s in SIGNALS {
            libc::sigaddset(&mut set, s);
        }
        libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
        std::thread::spawn(move || loop {
            let mut got = 0;
            if libc::sigwait(&set, &mut got) != 0 || tx.send(Msg::Signal(got)).is_err() {
                return;
            }
        });
    }
}

/// `file://` с экранированием: кириллица и пробелы в имени папки
fn uri(p: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut s = String::from("file://");
    for &b in p.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            s.push(b as char);
        } else {
            s.push_str(&format!("%{b:02X}"));
        }
    }
    s
}

/// файл — в буфер обмена: вставляется в чат и в файловый менеджер как файл
fn copy_file(p: &Path) {
    use std::io::Write;
    if let Ok(mut ch) = std::process::Command::new("wl-copy").args(["-t", "text/uri-list"]).stdin(std::process::Stdio::piped()).spawn() {
        if let Some(i) = ch.stdin.as_mut() {
            let _ = i.write_all((uri(p) + "\r\n").as_bytes());
        }
        drop(ch.stdin.take());
        let _ = ch.wait();
    }
}

/// записать: область в точках монитора; нулевая ширина — монитор целиком, пустое имя — монитор с фокусом
pub fn run(out: &str, at: R, cfg: crate::cfg::Cfg, fmt: Fmt, look: Look, lock: Option<std::fs::File>) -> i32 {
    let (tx, rx) = channel::channel::<Msg>();
    signals(tx.clone());
    let Ok(conn) = Connection::connect_to_env() else {
        eprintln!("yami-shot: no Wayland display");
        return 1;
    };
    let Ok((globals, mut queue)) = registry_queue_init::<App>(&conn) else { return 1 };
    let qh = queue.handle();
    let Ok(mut ev) = EventLoop::<'static, App>::try_new() else { return 1 };
    let handle = ev.handle();
    let _ = handle.insert_source(rx, |e, _, app: &mut App| {
        if let channel::Event::Msg(m) = e {
            app.on_msg(m);
        }
    });
    let (Ok(compositor), Ok(shm), Ok(layer_shell)) = (CompositorState::bind(&globals, &qh), Shm::bind(&globals, &qh), LayerShell::bind(&globals, &qh)) else {
        eprintln!("yami-shot: the compositor has no layer-shell");
        return 1;
    };
    let Ok(ctl) = Ctl::new() else { return 1 };
    let frac = match (globals.bind(&qh, 1..=1, ()), globals.bind(&qh, 1..=1, ())) {
        (Ok(f), Ok(v)) => Some((f, v)),
        _ => None,
    };
    let fonts = Fonts::with(look.font("shot"));
    let mut app = App {
        conn: conn.clone(),
        qh: qh.clone(),
        handle: handle.clone(),
        registry: RegistryState::new(&globals),
        seat: SeatState::new(&globals, &qh),
        outputs: OutputState::new(&globals, &qh),
        compositor,
        shm,
        layer_shell,
        frac,
        cursor_mgr: CursorShapeManager::bind(&globals, &qh).ok(),
        cursor_dev: None,
        cursor_now: None,
        serial: 0,
        pointer: None,
        surfs: vec![],
        next: 1,
        ptr: None,
        press: None,
        fonts,
        icons: Icons::new(""),
        look,
        tx: tx.clone(),
        ctl: ctl.clone(),
        plan: Plan { out: out.to_string(), area: None, cfg, fmt },
        area: at,
        view: View { stage: Stage::Wait, secs: 0, beat: 0, ask: false, fmt, time: None },
        watch: Watch::default(),
        t0: Instant::now(),
        left: None,
        going: false,
        beating: false,
        fade: None,
        pending: 0,
        over: false,
        code: 0,
        lock,
    };
    for _ in 0..2 {
        if queue.roundtrip(&mut app).is_err() {
            return 1;
        }
    }
    if app.plan.out.is_empty() {
        app.plan.out = crate::app::focused_output().unwrap_or_default();
    }
    let all = app.monitors();
    let Some((name, w, h)) = all.iter().find(|m| m.0 == app.plan.out).or_else(|| all.first()).cloned() else {
        eprintln!("yami-shot: no such monitor");
        return 1;
    };
    app.plan.out = name.clone();
    let scr = R::new(0, 0, w, h);
    let cut = at.inter(&scr);
    app.area = if at.w <= 0 || cut.w < 1 || cut.h < 1 { scr } else { cut };
    app.plan.area = (app.area != scr).then_some(app.area);
    app.furnish(&all, &name, w, h);
    let _ = WaylandSource::new(conn.clone(), queue).insert(handle.clone());
    {
        let (plan, tx) = (app.plan.clone(), tx);
        std::thread::spawn(move || {
            cap::run(plan, ctl, &|n| {
                let _ = tx.send(Msg::Note(n));
            })
        });
    }
    app.flush();
    while !(app.over && app.pending == 0) {
        if ev.dispatch(None, &mut app).is_err() {
            app.ctl.finish(STOP);
            break;
        }
        app.flush();
    }
    tell(None);
    app.code
}

impl App {
    fn monitors(&self) -> Vec<(String, i32, i32)> {
        self.outputs
            .outputs()
            .filter_map(|o| {
                let i = self.outputs.info(&o)?;
                let (w, h) = i.logical_size?;
                Some((i.name?, w, h))
            })
            .collect()
    }

    /// рамка и пульт; весь монитор в кадре — пульт уходит на соседний, а нет соседнего — запись
    /// останавливает та же клавиша или бар
    fn furnish(&mut self, all: &[(String, i32, i32)], name: &str, w: i32, h: i32) {
        let a = self.area;
        if self.plan.cfg.rec_frame {
            for e in recui::edges(a, w, h) {
                self.surface(Kind::Edge, name, e);
            }
        }
        let away = || all.iter().filter(|m| m.0 != name).find_map(|m| recui::pill_away(m.1, m.2).map(|p| (m.0.clone(), p)));
        if let Some((o, (x, y))) = recui::pill_at(a, w, h).map(|p| (name.to_string(), p)).or_else(away) {
            self.surface(Kind::Pill, &o, R::new(x, y, recui::PILL.0, recui::PILL.1));
        }
    }

    fn surface(&mut self, kind: Kind, name: &str, r: R) {
        let Some(o) = self.outputs.outputs().find(|o| self.outputs.info(o).is_some_and(|i| i.name.as_deref() == Some(name))) else { return };
        let s = self.compositor.create_surface(&self.qh);
        if kind == Kind::Edge {
            // рамка не ловит мышь: под ней чужие окна
            if let Ok(none) = Region::new(&self.compositor) {
                s.set_input_region(Some(none.wl_region()));
            }
        }
        let id = self.next;
        self.next += 1;
        let hidpi = self.frac.as_ref().map(|(f, v)| (f.get_fractional_scale(&s, &self.qh, id), v.get_viewport(&s, &self.qh, ())));
        let layer = self.layer_shell.create_layer_surface(&self.qh, s, Layer::Overlay, Some("yami-record"), Some(&o));
        layer.set_anchor(Anchor::TOP | Anchor::LEFT);
        layer.set_margin(r.y, 0, 0, r.x);
        layer.set_size(r.w as u32, r.h as u32);
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.commit();
        self.surfs.push(Surf { id, kind, layer, w: r.w, h: r.h, scale: 1.0, hidpi, pool: None, zones: vec![], ready: false, dirty: true, waiting: false, anim: false });
    }

    fn dirty(&mut self, kind: Kind) {
        for s in self.surfs.iter_mut().filter(|s| s.kind == kind) {
            s.dirty = true;
        }
    }

    fn after(&self, d: Duration, f: impl FnMut(&mut App) -> Option<Duration> + 'static) {
        let mut f = f;
        let _ = self.handle.insert_source(Timer::from_duration(d), move |_, _, app: &mut App| f(app).map_or(TimeoutAction::Drop, TimeoutAction::ToDuration));
    }

    fn work<F: FnOnce() + Send + 'static>(&mut self, f: F) {
        self.pending += 1;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            f();
            let _ = tx.send(Msg::Finished);
        });
    }

    fn on_msg(&mut self, m: Msg) {
        match m {
            Msg::Finished => self.pending = self.pending.saturating_sub(1),
            Msg::Signal(libc::SIGUSR1) => self.pause(),
            // второй раз «стоп», пока файл дописывается, ничего не ломает
            Msg::Signal(libc::SIGUSR2) => self.ctl.finish(CANCEL),
            Msg::Signal(_) => self.stop(),
            Msg::Note(n) => self.on_note(n),
        }
    }

    fn on_note(&mut self, n: Note) {
        match n {
            Note::Ready => {
                let n = self.plan.cfg.rec_count.min(10);
                if n == 0 {
                    // выделение и его панель успевают исчезнуть с экрана
                    let rest = Duration::from_millis(300).saturating_sub(self.t0.elapsed());
                    self.after(rest, |app| {
                        app.go();
                        None
                    });
                    return;
                }
                self.left = Some((n, Instant::now()));
                let name = self.plan.out.clone();
                if let Some((_, w, h)) = self.monitors().into_iter().find(|m| m.0 == name) {
                    let (x, y) = recui::count_at(self.area, w, h);
                    self.surface(Kind::Count, &name, R::new(x, y, recui::COUNT.0, recui::COUNT.1));
                }
                self.after(Duration::from_secs(1), |app| {
                    let (n, _) = app.left?;
                    if n <= 1 {
                        app.go();
                        return None;
                    }
                    app.left = Some((n - 1, Instant::now()));
                    app.dirty(Kind::Count);
                    Some(Duration::from_secs(1))
                });
            }
            Note::Started => {
                self.surfs.retain(|s| s.kind != Kind::Count);
                self.watch = Watch { start: Some(Instant::now()), wall: unix_ms(), ..Watch::default() };
                self.view.stage = Stage::Rec;
                self.publish();
                self.dirty(Kind::Pill);
                self.dirty(Kind::Edge);
                self.beat();
            }
            Note::Saving(p) => {
                if !matches!(self.view.stage, Stage::Save(_)) {
                    // дальше только дописать файл: рамка не нужна, а новую запись уже можно начинать
                    self.surfs.retain(|s| s.kind == Kind::Pill);
                    self.lock = None;
                    tell(None);
                }
                self.view.stage = Stage::Save(p);
                self.dirty(Kind::Pill);
                self.beat();
            }
            Note::Done(d) => self.finished(*d),
            Note::Failed(e) => {
                self.code = 1;
                self.note(tr("запись не вышла").to_string(), e);
                self.leave();
            }
            Note::Cancelled => self.leave(),
        }
    }

    /// отсчёт кончился. Его окно сначала становится пустым: композиторы с анимацией закрытия слоёв
    /// оставили бы гаснущую цифру в первых кадрах
    fn go(&mut self) {
        if self.going {
            return;
        }
        (self.going, self.left) = (true, None);
        self.dirty(Kind::Count);
        let wait = if self.surfs.iter().any(|s| s.kind == Kind::Count) { 60 } else { 0 };
        self.after(Duration::from_millis(wait), |app| {
            app.ctl.go.store(true, Relaxed);
            app.ctl.poke();
            None
        });
    }

    /// шаг таймера: точка мигает, секунды идут; на паузе и без пульта таймера нет
    fn beat(&mut self) {
        if self.beating || !self.surfs.iter().any(|s| s.kind == Kind::Pill) {
            return;
        }
        self.beating = true;
        self.after(BEAT, |app| {
            if !matches!(app.view.stage, Stage::Rec | Stage::Save(_)) {
                app.beating = false;
                return None;
            }
            app.view.beat = app.view.beat.wrapping_add(1);
            app.dirty(Kind::Pill);
            Some(BEAT)
        });
    }

    fn publish(&self) {
        let ms = |d: Duration| d.as_millis() as u64;
        let paused = self.watch.since.map(|s| ms(s.duration_since(self.watch.start.unwrap_or(s)).saturating_sub(self.watch.lost)));
        tell(Some(serde_json::json!({ "pid": std::process::id(), "start": self.watch.wall + ms(self.watch.lost), "paused": paused, "kind": self.plan.fmt.id() })));
    }

    fn pause(&mut self) {
        let on = match self.view.stage {
            Stage::Rec => true,
            Stage::Pause => false,
            _ => return,
        };
        if on {
            self.watch.since = Some(Instant::now());
        } else if let Some(s) = self.watch.since.take() {
            self.watch.lost += s.elapsed();
        }
        self.ctl.paused.store(on, Relaxed);
        self.ctl.poke();
        self.view.stage = if on { Stage::Pause } else { Stage::Rec };
        self.publish();
        self.dirty(Kind::Pill);
        self.dirty(Kind::Edge);
        if !on {
            self.beat();
        }
    }

    fn stop(&mut self) {
        // остановили на отсчёте — записывать нечего (cap.rs отменит сам)
        self.view.ask = false;
        self.ctl.finish(STOP);
    }

    fn act(&mut self, a: Act) {
        match a {
            Act::Block => {}
            Act::Pause => self.pause(),
            Act::Stop => self.stop(),
            Act::Keep => self.view.ask = false,
            Act::Now => self.go(),
            // выбросить записанное — со второго щелчка; на отсчёте терять нечего
            Act::Drop if self.view.ask || self.view.stage == Stage::Wait => self.ctl.finish(CANCEL),
            Act::Drop => self.view.ask = true,
        }
        self.dirty(Kind::Pill);
    }

    fn note(&mut self, head: String, body: String) {
        self.work(move || {
            crate::notify::send(&head, &body, None, &[], 0);
        });
    }

    fn finished(&mut self, d: Done) {
        self.view.ask = false;
        let what = format!("{} · {}", recui::time(d.secs.round() as u64), recui::bytes(d.bytes));
        self.view.stage = Stage::Done(what.clone());
        self.dirty(Kind::Pill);
        println!("{}", d.path.display());
        if self.surfs.is_empty() {
            self.over = true;
        } else {
            self.after(SHOWN, |app| {
                app.leave();
                None
            });
        }
        let copy = self.plan.cfg.copy;
        if copy {
            let p = d.path.clone();
            self.work(move || copy_file(&p));
        }
        if !self.plan.cfg.notify && d.why.is_none() {
            return;
        }
        let gif = self.plan.fmt == Fmt::Gif;
        let head = tr(match (gif, copy) {
            (true, true) => "гифка готова и скопирована",
            (true, false) => "гифка готова",
            (false, true) => "запись готова и скопирована",
            (false, false) => "запись готова",
        })
        .to_string();
        let name = d.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut body = format!("{name}\n{what}");
        if let Some(w) = d.why {
            eprintln!("yami-shot: recording ended early: {w}");
            body = format!("{body}\n{}", tr(w));
        }
        let actions = [("default", "открыть"), ("folder", "в папке")].map(|(k, v)| (k.to_string(), tr(v).to_string()));
        self.work(move || {
            let picked = crate::notify::send(&head, &body, d.thumb.as_ref(), &actions, 30);
            let at = match picked.as_deref() {
                Some("folder") => d.path.parent().map(Path::to_path_buf),
                Some("default") => Some(d.path),
                _ => None,
            };
            if let Some(p) = at {
                let _ = std::process::Command::new("xdg-open").arg(p).spawn();
            }
        });
    }

    /// всё убрать: пульт растворяется, остальное — сразу
    fn leave(&mut self) {
        self.lock = None;
        self.surfs.retain(|s| s.kind == Kind::Pill);
        tell(None);
        if self.surfs.is_empty() || self.look.dur(APPEAR) <= 0.0 {
            self.surfs.clear();
            self.over = true;
            return;
        }
        self.fade.get_or_insert_with(Instant::now);
        self.dirty(Kind::Pill);
        // пульт на выключенном мониторе не получит кадра — уходить всё равно пора
        self.after(Duration::from_millis(self.look.dur(APPEAR) as u64 + 100), |app| {
            app.surfs.clear();
            app.over = true;
            None
        });
    }

    fn flush(&mut self) {
        for i in 0..self.surfs.len() {
            let s = &self.surfs[i];
            if s.dirty && s.ready && !s.waiting {
                self.draw(i);
            }
        }
        let _ = self.conn.flush();
    }

    fn draw(&mut self, i: usize) {
        self.view.secs = self.watch.secs();
        let ms = self.look.dur(APPEAR);
        let since = |t: Instant| if ms > 0.0 { (t.elapsed().as_secs_f32() * 1000.0 / ms).min(1.0) } else { 1.0 };
        let s = &mut self.surfs[i];
        s.dirty = false;
        let (w, h) = (s.w, s.h);
        let (pw, ph) = if s.hidpi.is_none() || s.scale == 1.0 { (w, h) } else { yami_px::gfx::phys(w, h, s.scale) };
        if pw <= 0 || ph <= 0 {
            return;
        }
        let need = (pw * ph * 4) as usize;
        if s.pool.as_ref().is_none_or(|p| p.len() < need) {
            s.pool = SlotPool::new(need * 2, &self.shm).ok();
        }
        let Some(pool) = s.pool.as_mut() else { return };
        let Ok((buffer, bytes)) = pool.create_buffer(pw, ph, pw * 4, wl_shm::Format::Argb8888) else { return };
        // SAFETY: slot-пул выравнивает буфер по 4 байтам (ARGB8888), длина кратна 4
        let out = unsafe { std::slice::from_raw_parts_mut(bytes.as_mut_ptr() as *mut u32, bytes.len() / 4) };
        out.fill(0);
        let up = (pw, ph) != (w, h);
        let mut scratch = vec![0u32; if up { (w * h) as usize } else { 0 }];
        {
            let buf: &mut [u32] = if up { &mut scratch } else { out };
            let ptr = self.ptr.filter(|p| p.0 == s.id).map(|p| (p.1, p.2));
            let down = self.press.is_some_and(|p| p.0 == s.id);
            let mut ui: recui::Ui = yami_px::ui::Ui { cv: Canvas::new(buf, w, h), f: &mut self.fonts, ic: &mut self.icons, t: self.look.theme, zones: vec![], ptr, down, anim: false, blink: false, tr };
            match s.kind {
                Kind::Edge => recui::edge(&mut ui, w, h, self.view.stage != Stage::Pause),
                Kind::Count => {
                    if let Some((n, at)) = self.left {
                        let k = since(at);
                        // без анимаций кольцо убывает раз в секунду
                        ui.anim = ms > 0.0;
                        let gone = if ms > 0.0 { at.elapsed().as_secs_f32() } else { 0.0 };
                        recui::count(&mut ui, n, self.plan.cfg.rec_count.min(10), k, gone);
                    }
                }
                Kind::Pill => {
                    let k = self.fade.map_or(since(self.t0), |f| 1.0 - since(f));
                    self.view.time = (ms > 0.0).then(|| self.t0.elapsed().as_secs_f32());
                    ui.anim = k < 1.0 && k > 0.0;
                    recui::pill(&mut ui, &self.view, k);
                }
            }
            s.zones = std::mem::take(&mut ui.zones);
            s.anim = ui.anim;
        }
        if up {
            yami_px::gfx::upscale(&scratch, w, h, out, pw, ph);
        }
        if let Some((_, vp)) = &s.hidpi {
            vp.set_destination(w, h);
        }
        let surf = s.layer.wl_surface().clone();
        surf.damage_buffer(0, 0, pw, ph);
        if s.anim || s.kind == Kind::Pill {
            surf.frame(&self.qh, surf.clone());
            s.waiting = true;
        }
        let _ = buffer.attach_to(&surf);
        surf.commit();
    }

    fn zone_at(&self, id: u32, x: f64, y: f64) -> Option<Zone<Act>> {
        self.surfs.iter().find(|s| s.id == id)?.zones.iter().rev().find(|z| z.r.contains(x, y)).cloned()
    }

    fn on_pointer(&mut self, e: &PointerEvent) {
        let Some((id, kind)) = self.surfs.iter().find(|s| s.layer.wl_surface() == &e.surface).map(|s| (s.id, s.kind)) else { return };
        let (x, y) = e.position;
        match e.kind {
            PointerEventKind::Enter { serial } => {
                (self.serial, self.cursor_now) = (serial, None);
                self.ptr = Some((id, x, y));
            }
            PointerEventKind::Leave { .. } => (self.ptr, self.press) = (None, None),
            PointerEventKind::Motion { .. } => self.ptr = Some((id, x, y)),
            PointerEventKind::Press { button: 0x110, .. } => self.press = self.zone_at(id, x, y).map(|z| (id, z.act)),
            PointerEventKind::Release { button: 0x110, .. } => {
                if let Some((pid, a)) = self.press.take() {
                    if pid == id && self.zone_at(id, x, y).is_some_and(|z| z.act == a) {
                        self.act(a);
                    }
                }
            }
            _ => return,
        }
        if self.ptr.is_some() {
            let c = if self.zone_at(id, x, y).is_some_and(|z| z.cur == Cur::Pointer) { Shape::Pointer } else { Shape::Default };
            if self.cursor_now != Some(c) {
                self.cursor_now = Some(c);
                if let Some(d) = &self.cursor_dev {
                    d.set_shape(self.serial, c);
                }
            }
        }
        // отсчёт от мыши не меняется
        if kind == Kind::Pill {
            self.dirty(Kind::Pill);
        }
    }
}

impl CompositorHandler for App {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: i32) {}
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, surf: &wl_surface::WlSurface, _: u32) {
        for s in self.surfs.iter_mut().filter(|s| s.layer.wl_surface() == surf) {
            s.waiting = false;
            s.dirty |= s.anim;
        }
    }
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl LayerShellHandler for App {
    /// монитор пропал: окна уходят, а запись дописывает нить захвата
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, l: &LayerSurface) {
        self.surfs.retain(|s| &s.layer != l);
    }
    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, l: &LayerSurface, c: LayerSurfaceConfigure, _: u32) {
        for s in self.surfs.iter_mut().filter(|s| &s.layer == l) {
            if c.new_size.0 > 0 && c.new_size.1 > 0 {
                (s.w, s.h) = (c.new_size.0 as i32, c.new_size.1 as i32);
            }
            (s.ready, s.dirty, s.waiting) = (true, true, false);
        }
        self.flush();
    }
}

impl SeatHandler for App {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat, cap: Capability) {
        if cap == Capability::Pointer && self.pointer.is_none() {
            if let Ok(p) = self.seat.get_pointer(qh, &seat) {
                self.cursor_dev = self.cursor_mgr.as_ref().map(|m| m.get_shape_device(&p, qh));
                self.pointer = Some(p);
            }
        }
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat, _: Capability) {}
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl PointerHandler for App {
    fn pointer_frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_pointer::WlPointer, events: &[PointerEvent]) {
        for e in events {
            self.on_pointer(e);
        }
    }
}

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}

impl Dispatch<frac_mgr::WpFractionalScaleManagerV1, ()> for App {
    fn event(_: &mut Self, _: &frac_mgr::WpFractionalScaleManagerV1, _: frac_mgr::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<wp_viewporter::WpViewporter, ()> for App {
    fn event(_: &mut Self, _: &wp_viewporter::WpViewporter, _: wp_viewporter::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<wp_viewport::WpViewport, ()> for App {
    fn event(_: &mut Self, _: &wp_viewport::WpViewport, _: wp_viewport::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<frac::WpFractionalScaleV1, u32> for App {
    fn event(app: &mut Self, _: &frac::WpFractionalScaleV1, e: frac::Event, id: &u32, _: &Connection, _: &QueueHandle<Self>) {
        let frac::Event::PreferredScale { scale } = e else { return };
        for s in app.surfs.iter_mut().filter(|s| s.id == *id) {
            (s.scale, s.dirty) = (scale as f64 / 120.0, true);
        }
    }
}

delegate_compositor!(App);
delegate_output!(App);
delegate_shm!(App);
delegate_seat!(App);
delegate_pointer!(App);
delegate_layer!(App);
delegate_registry!(App);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_becomes_a_valid_uri() {
        assert_eq!(uri(Path::new("/home/я/a b%.mp4")), "file:///home/%D1%8F/a%20b%25.mp4"); // i18n-ok
    }

    #[test]
    fn pauses_do_not_count() {
        let now = Instant::now();
        let ago = |s| now.checked_sub(Duration::from_secs(s)).unwrap();
        let w = Watch { start: Some(ago(60)), wall: 0, lost: Duration::from_secs(20), since: Some(ago(10)) };
        assert_eq!(w.secs(), 30);
        assert_eq!(Watch::default().secs(), 0);
    }
}
