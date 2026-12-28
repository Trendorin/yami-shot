// Захват для записи: своя нить со своим соединением Wayland берёт область экрана через wlr-screencopy
// и отдаёт кадры кодировщику. copy_with_damage ждёт перемен на экране — неподвижный экран не стоит ничего.

use crate::enc::{self, Enc, Fmt, Job, Pic};
use crate::mkv;
use crate::yuv::{self, Px, Src};
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use wayland_client::{
    globals::{registry_queue_init, GlobalListContents},
    protocol::{wl_buffer, wl_output, wl_registry, wl_shm, wl_shm_pool},
    Connection, Dispatch, EventQueue, QueueHandle, WEnum,
};
use wayland_protocols_wlr::screencopy::v1::client::{zwlr_screencopy_frame_v1 as fr, zwlr_screencopy_manager_v1 as mgr};
use yami_px::gfx::{Img, R};

pub const RUN: u8 = 0;
pub const STOP: u8 = 1;
pub const CANCEL: u8 = 2;

/// пульт записи: общий для окна, сигналов и нитей
pub struct Ctl {
    pub end: AtomicU8,
    pub paused: AtomicBool,
    /// отсчёт кончился, можно начинать
    pub go: AtomicBool,
    /// будит нить захвата, пока она ждёт экран
    wake: OwnedFd,
}

impl Ctl {
    pub fn new() -> io::Result<Arc<Ctl>> {
        // SAFETY: свежий дескриптор, владелец один
        let fd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: дескриптор только что получен и больше никому не отдан
        let wake = unsafe { OwnedFd::from_raw_fd(fd) };
        Ok(Arc::new(Ctl { end: AtomicU8::new(RUN), paused: AtomicBool::new(false), go: AtomicBool::new(false), wake }))
    }
    pub fn poke(&self) {
        // SAFETY: запись восьми байт из живой переменной в свой eventfd
        unsafe { libc::write(self.wake.as_raw_fd(), (&1u64 as *const u64).cast(), 8) };
    }
    pub fn finish(&self, how: u8) {
        // отмена важнее остановки: пришла второй — тоже действует
        self.end.fetch_max(how, Relaxed);
        self.poke();
    }
    fn ended(&self) -> bool {
        self.end.load(Relaxed) != RUN
    }
    pub fn cancelled(&self) -> bool {
        self.end.load(Relaxed) == CANCEL
    }
}

/// что записать
#[derive(Clone)]
pub struct Plan {
    pub out: String,
    /// область в точках монитора; пусто — весь монитор
    pub area: Option<R>,
    pub cfg: crate::cfg::Cfg,
    pub fmt: Fmt,
}

pub enum Note {
    /// захват и кодировщик готовы: можно отсчитывать
    Ready,
    Started,
    /// запись остановлена, файл дописывается: доля готового (< 0 — неизвестна)
    Saving(f32),
    Done(Box<Done>),
    Failed(String),
    Cancelled,
}

pub struct Done {
    pub path: PathBuf,
    pub thumb: Option<Img>,
    pub secs: f64,
    pub bytes: u64,
    /// остановилась сама: кончается место, пропал монитор
    pub why: Option<&'static str>,
}

// ── время ──────────────────────────────────────────────────────────────────
fn now() -> u64 {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: указатель на живую структуру
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) };
    t.tv_sec as u64 * 1000 + t.tv_nsec as u64 / 1_000_000
}

/// время записи без пауз, миллисекунды
#[derive(Default, Clone, Copy)]
struct Clock {
    start: u64,
    lost: u64,
    since: Option<u64>,
}

impl Clock {
    fn at(&self, t: u64) -> u64 {
        self.since.map_or(t, |s| s.min(t)).saturating_sub(self.start + self.lost)
    }
    fn pause(&mut self, t: u64) {
        self.since.get_or_insert(t);
    }
    fn resume(&mut self, t: u64) {
        if let Some(s) = self.since.take() {
            self.lost += t.saturating_sub(s);
        }
    }
}

// ── труба в кодировщик ─────────────────────────────────────────────────────
struct Pipe {
    to: Option<ChildStdin>,
    clock: Clock,
    /// последняя отметка картинки: следующая обязана быть больше
    last: Option<u64>,
    /// сколько отсчётов звука уже ушло в каждую дорожку
    sent: Vec<u64>,
}

const PCM_MS: u64 = mkv::RATE as u64 / 1000;
static SILENCE: [u8; 4 * mkv::RATE as usize / 10] = [0; 4 * mkv::RATE as usize / 10];

impl Pipe {
    fn frame(&mut self, at: u64, data: &[u8]) -> io::Result<u64> {
        let ms = self.last.map_or(self.clock.at(at), |l| self.clock.at(at).max(l + 1));
        self.last = Some(ms);
        let Some(w) = self.to.as_mut() else { return Ok(ms) };
        mkv::video(w, ms, data)?;
        Ok(ms)
    }

    /// тишина до отметки ms: источник молчит — дорожка всё равно идёт вровень с картинкой
    fn hush(&mut self, track: usize, ms: u64) -> io::Result<()> {
        while self.sent[track] + 10 * PCM_MS <= ms * PCM_MS {
            let n = ((ms * PCM_MS - self.sent[track]) as usize * 4).min(SILENCE.len());
            self.sound(track, &SILENCE[..n])?;
        }
        Ok(())
    }

    fn sound(&mut self, track: usize, pcm: &[u8]) -> io::Result<()> {
        let at = self.sent[track] / PCM_MS;
        self.sent[track] += pcm.len() as u64 / 4;
        self.to.as_mut().map_or(Ok(()), |w| mkv::audio(w, track, at, pcm))
    }

    /// кусок, который кончился сейчас. Часы звуковой карты и экрана расходятся: отстал — тишина, ушёл вперёд — кусок лишний
    fn heard(&mut self, track: usize, pcm: &[u8]) -> io::Result<()> {
        let end = self.clock.at(now());
        let len = pcm.len() as u64 / 4 / PCM_MS;
        if self.sent[track] / PCM_MS + 120 + len < end {
            self.hush(track, end.saturating_sub(len))?;
        }
        if self.sent[track] / PCM_MS > end + 120 {
            return Ok(());
        }
        self.sound(track, pcm)
    }
}

/// источники звука: система, микрофон или оба
fn sources(id: &str) -> &'static [&'static str] {
    match id {
        "system" => &["@DEFAULT_MONITOR@"],
        "mic" => &["@DEFAULT_SOURCE@"],
        "both" => &["@DEFAULT_MONITOR@", "@DEFAULT_SOURCE@"],
        _ => &[],
    }
}

/// нить одной дорожки; процесс parec снимает Drop
struct Ear(std::process::Child);

impl Drop for Ear {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn listen(pipe: &Arc<Mutex<Pipe>>, track: usize, source: &str) -> Option<Ear> {
    let exe = yami_px::paths::find_exe("parec")?;
    let mut c = Command::new(exe);
    c.args(["--raw", "--format=s16le", "--channels=2", "--latency-msec=40", "--client-name=yami-shot"]).arg(format!("--rate={}", mkv::RATE)).arg(format!("--device={source}"));
    use std::os::unix::process::CommandExt;
    // SAFETY: после fork — один prctl: запись убили, микрофон слушать больше некому
    unsafe {
        c.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
            Ok(())
        });
    }
    let mut ch = c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).process_group(0).spawn().ok()?;
    let mut from = ch.stdout.take()?;
    let pipe = pipe.clone();
    std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        let mut have = 0;
        while let Ok(n) = from.read(&mut buf[have..]) {
            if n == 0 {
                break;
            }
            have += n;
            // отсчёт стерео — четыре байта: остаток ждёт следующего чтения
            let whole = have & !3;
            {
                let Ok(mut p) = pipe.lock() else { break };
                if p.to.is_none() {
                    break;
                }
                if p.clock.since.is_none() && p.clock.start > 0 && p.heard(track, &buf[..whole]).is_err() {
                    break;
                }
            }
            buf.copy_within(whole..have, 0);
            have -= whole;
        }
    });
    Some(Ear(ch))
}

// ── экран ──────────────────────────────────────────────────────────────────
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Shape {
    fmt: wl_shm::Format,
    w: u32,
    h: u32,
    stride: u32,
}

#[derive(Default)]
struct Scr {
    outs: Vec<(wl_output::WlOutput, String, Option<wl_output::Transform>)>,
    shape: Option<Shape>,
    done: bool,
    ready: Option<u64>,
    failed: bool,
    flip: bool,
    dmg: Option<(usize, usize)>,
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Scr {
    fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}
macro_rules! silent {
    ($($t:ty),*) => {$(
        impl Dispatch<$t, ()> for Scr {
            fn event(_: &mut Self, _: &$t, _: <$t as wayland_client::Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
        }
    )*};
}
silent!(wl_shm::WlShm, wl_shm_pool::WlShmPool, wl_buffer::WlBuffer, mgr::ZwlrScreencopyManagerV1);

impl Dispatch<wl_output::WlOutput, ()> for Scr {
    fn event(s: &mut Self, o: &wl_output::WlOutput, e: wl_output::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        let Some(x) = s.outs.iter_mut().find(|x| &x.0 == o) else { return };
        match e {
            wl_output::Event::Name { name } => x.1 = name,
            wl_output::Event::Geometry { transform: WEnum::Value(t), .. } => x.2 = Some(t),
            _ => {}
        }
    }
}

impl Dispatch<fr::ZwlrScreencopyFrameV1, ()> for Scr {
    fn event(s: &mut Self, f: &fr::ZwlrScreencopyFrameV1, e: fr::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match e {
            fr::Event::Buffer { format: WEnum::Value(fmt), width: w, height: h, stride } => {
                s.shape = Some(Shape { fmt, w, h, stride });
                s.done |= wayland_client::Proxy::version(f) < 3;
            }
            fr::Event::BufferDone => s.done = true,
            fr::Event::Flags { flags: WEnum::Value(v) } => s.flip = v.contains(fr::Flags::YInvert),
            fr::Event::Damage { y, height, .. } => {
                let (a, b) = (y as usize, y.saturating_add(height) as usize);
                s.dmg = Some(s.dmg.map_or((a, b), |d| (d.0.min(a), d.1.max(b))));
            }
            fr::Event::Ready { tv_sec_hi, tv_sec_lo, tv_nsec } => s.ready = Some((((tv_sec_hi as u64) << 32) | tv_sec_lo as u64) * 1000 + tv_nsec as u64 / 1_000_000),
            fr::Event::Failed => s.failed = true,
            _ => {}
        }
    }
}

/// общая память кадра: композитор пишет, мы читаем
struct Mem {
    fd: OwnedFd,
    ptr: *mut libc::c_void,
    len: usize,
}

impl Mem {
    fn new(len: usize) -> io::Result<Mem> {
        // SAFETY: имя — строка с нулём, дескриптор сразу получает владельца
        let fd = unsafe { libc::memfd_create(c"yami-rec".as_ptr(), libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: дескриптор только что получен
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        // SAFETY: свой дескриптор; размер закреплён печатью — обрезать файл и уронить чтение никто не сможет
        let ok = unsafe { libc::ftruncate(fd.as_raw_fd(), len as libc::off_t) == 0 && libc::fcntl(fd.as_raw_fd(), libc::F_ADD_SEALS, libc::F_SEAL_SHRINK | libc::F_SEAL_GROW) == 0 };
        if !ok {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: отображается ровно длина файла, снимается в Drop
        let ptr = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_SHARED, fd.as_raw_fd(), 0) };
        if ptr == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        Ok(Mem { fd, ptr, len })
    }
    fn bytes(&self) -> &[u8] {
        // SAFETY: отображение живо, пока жив self; кадр читается только после Ready — композитор его уже дописал
        unsafe { std::slice::from_raw_parts(self.ptr.cast(), self.len) }
    }
}

impl Drop for Mem {
    fn drop(&mut self) {
        // SAFETY: то самое отображение из new
        unsafe { libc::munmap(self.ptr, self.len) };
    }
}

/// раскладка точек; десятибитный экран (HDR) сначала сводится к восьми битам
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Px(Px),
    /// красный в старших битах (Xrgb2101010) или синий
    Ten(bool),
}

fn kind(f: wl_shm::Format) -> Option<Kind> {
    use wl_shm::Format::*;
    Some(match f {
        Xrgb8888 | Argb8888 => Kind::Px(Px::Bgrx),
        Xbgr8888 | Abgr8888 => Kind::Px(Px::Rgbx),
        Bgr888 => Kind::Px(Px::Rgb),
        Rgb888 => Kind::Px(Px::Bgr),
        Xrgb2101010 | Argb2101010 => Kind::Ten(true),
        Xbgr2101010 | Abgr2101010 => Kind::Ten(false),
        _ => return None,
    })
}

fn eight(from: &[u8], to: &mut [u8], red_high: bool) {
    for (p, q) in from.as_chunks::<4>().0.iter().zip(to.as_chunks_mut::<4>().0) {
        let v = u32::from_le_bytes(*p);
        let (hi, mid, lo) = ((v >> 22) as u8, (v >> 12) as u8, (v >> 2) as u8);
        *q = if red_high { [lo, mid, hi, 255] } else { [hi, mid, lo, 255] };
    }
}

/// повёрнутый монитор композитор отдаёт как есть, боком
fn turn(t: Option<wl_output::Transform>) -> (&'static str, bool) {
    use wl_output::Transform as T;
    match t.unwrap_or(T::Normal) {
        T::_90 => ("transpose=clock", true),
        T::_180 => ("hflip,vflip", false),
        T::_270 => ("transpose=cclock", true),
        T::Flipped => ("hflip", false),
        T::Flipped90 => ("transpose=cclock_flip", true),
        T::Flipped180 => ("vflip", false),
        T::Flipped270 => ("transpose=clock_flip", true),
        _ => ("", false),
    }
}

struct Grab {
    conn: Connection,
    queue: EventQueue<Scr>,
    st: Scr,
    mgr: mgr::ZwlrScreencopyManagerV1,
    out: wl_output::WlOutput,
    turn: &'static str,
    area: Option<R>,
    cursor: bool,
    shape: Shape,
    kind: Kind,
    mem: Mem,
    buf: wl_buffer::WlBuffer,
    /// восьмибитная копия десятибитного кадра
    flat: Vec<u8>,
}

impl Grab {
    fn open(plan: &Plan) -> Result<Grab, String> {
        let conn = Connection::connect_to_env().map_err(|e| e.to_string())?;
        let (globals, mut queue) = registry_queue_init::<Scr>(&conn).map_err(|e| e.to_string())?;
        let qh = queue.handle();
        let mgr: mgr::ZwlrScreencopyManagerV1 = globals.bind(&qh, 1..=3, ()).map_err(|_| crate::i18n::tr("композитор не даёт снимать экран").to_string())?;
        let shm: wl_shm::WlShm = globals.bind(&qh, 1..=1, ()).map_err(|e| e.to_string())?;
        let mut st = Scr::default();
        for g in globals.contents().clone_list().iter().filter(|g| g.interface == "wl_output") {
            let o: wl_output::WlOutput = globals.registry().bind(g.name, g.version.min(4), &qh, ());
            st.outs.push((o, String::new(), None));
        }
        queue.roundtrip(&mut st).map_err(|e| e.to_string())?;
        let found = st.outs.iter().find(|o| o.1 == plan.out).or_else(|| st.outs.first().filter(|_| st.outs.len() == 1 || plan.out.is_empty()));
        let Some((out, _, t)) = found.cloned() else { return Err(crate::i18n::tr("монитор пропал").to_string()) };
        // пробный кадр: размер в точках буфера и раскладку знает только композитор
        let f = ask(&mgr, &out, plan.area, plan.cfg.rec_cursor, &qh);
        while !st.done && !st.failed {
            queue.blocking_dispatch(&mut st).map_err(|e| e.to_string())?;
        }
        f.destroy();
        let refused = || crate::i18n::tr("композитор не отдал кадр").to_string();
        let shape = st.shape.filter(|_| !st.failed).ok_or_else(refused)?;
        let kind = kind(shape.fmt).ok_or_else(|| format!("{}: {:?}", refused(), shape.fmt))?;
        let bpp = if let Kind::Px(p) = kind { p.bytes() } else { 4 };
        let len = (shape.stride as usize).checked_mul(shape.h as usize).filter(|n| *n > 0 && *n <= i32::MAX as usize && shape.stride as usize >= shape.w as usize * bpp).ok_or_else(refused)?;
        let mem = Mem::new(len).map_err(|e| e.to_string())?;
        let pool = shm.create_pool(mem.fd.as_fd(), len as i32, &qh, ());
        let buf = pool.create_buffer(0, shape.w as i32, shape.h as i32, shape.stride as i32, shape.fmt, &qh, ());
        pool.destroy();
        let flat = if matches!(kind, Kind::Ten(_)) { vec![0; shape.w as usize * shape.h as usize * 4] } else { vec![] };
        Ok(Grab { conn, queue, st, mgr, out, turn: turn(t).0, area: plan.area, cursor: plan.cfg.rec_cursor, shape, kind, mem, buf, flat })
    }

    /// размер кадра для кодировщика: у видео стороны чётные
    fn size(&self, fmt: Fmt) -> (usize, usize) {
        let (w, h) = (self.shape.w as usize, self.shape.h as usize);
        if fmt == Fmt::Gif { (w, h) } else { (w & !1, h & !1) }
    }

    /// ждать события экрана не дольше ms; пульт будит раньше
    fn wait(&mut self, ctl: &Ctl, ms: i32) -> Result<(), String> {
        let bad = |e: &dyn std::fmt::Display| e.to_string();
        if self.queue.dispatch_pending(&mut self.st).map_err(|e| bad(&e))? > 0 {
            return Ok(());
        }
        let _ = self.conn.flush();
        let Some(guard) = self.queue.prepare_read() else { return Ok(()) };
        let mut fds = [guard.connection_fd().as_raw_fd(), ctl.wake.as_raw_fd()].map(|fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 });
        // SAFETY: массив из двух живых дескрипторов
        let n = unsafe { libc::poll(fds.as_mut_ptr(), 2, ms) };
        drain(ctl, fds[1].revents);
        if n > 0 && fds[0].revents != 0 {
            match guard.read() {
                // пришло только то, что уже никому не нужно (события убранного кадра), — это не обрыв
                Err(wayland_client::backend::WaylandError::Io(e)) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) => {}
                r => drop(r.map_err(|e| bad(&e))?),
            }
        } else {
            drop(guard);
        }
        self.queue.dispatch_pending(&mut self.st).map_err(|e| bad(&e))?;
        Ok(())
    }

    /// новые строки кадра — в data; false — ничего не поменялось
    fn take(&mut self, fmt: Fmt, data: &mut [u8], whole: bool) {
        let h = self.shape.h as usize;
        let rows = match self.st.dmg {
            Some((a, b)) if !whole => a.min(h)..b.min(h),
            _ => 0..h,
        };
        let (w, stride) = (self.shape.w as usize, self.shape.stride as usize);
        let src = match self.kind {
            Kind::Px(px) => Src { data: self.mem.bytes(), stride, px, w, h, flip: self.st.flip },
            Kind::Ten(red) => {
                let mem = self.mem.bytes();
                for y in rows.clone() {
                    eight(&mem[y * stride..y * stride + w * 4], &mut self.flat[y * w * 4..(y + 1) * w * 4], red);
                }
                Src { data: &self.flat, stride: w * 4, px: Px::Bgrx, w, h, flip: self.st.flip }
            }
        };
        match fmt {
            Fmt::Gif => yuv::bgra(&src, rows, self.size(fmt), data),
            _ => yuv::nv12(&src, rows, self.size(fmt), data),
        }
    }
}

fn drain(ctl: &Ctl, got: i16) {
    if got & libc::POLLIN != 0 {
        let mut v = 0u64;
        // SAFETY: чтение восьми байт в живую переменную; eventfd неблокирующий
        unsafe { libc::read(ctl.wake.as_raw_fd(), (&mut v as *mut u64).cast(), 8) };
    }
}

/// сон, который прерывает пульт
fn nap(ctl: &Ctl, ms: u64) {
    let mut p = libc::pollfd { fd: ctl.wake.as_raw_fd(), events: libc::POLLIN, revents: 0 };
    // SAFETY: один живой дескриптор
    unsafe { libc::poll(&mut p, 1, ms.min(60_000) as i32) };
    drain(ctl, p.revents);
}

fn ask(m: &mgr::ZwlrScreencopyManagerV1, out: &wl_output::WlOutput, area: Option<R>, cursor: bool, qh: &QueueHandle<Scr>) -> fr::ZwlrScreencopyFrameV1 {
    match area {
        Some(r) => m.capture_output_region(cursor as i32, out, r.x, r.y, r.w, r.h, qh, ()),
        None => m.capture_output(cursor as i32, out, qh, ()),
    }
}

/// свободное место в папке, байты
fn room(p: &Path) -> u64 {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(p.as_os_str().as_bytes()) else { return u64::MAX };
    // SAFETY: структура из нулей — допустимое начальное значение, строка с нулём жива до конца вызова
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return u64::MAX;
    }
    s.f_bavail as u64 * s.f_frsize as u64
}

/// меньше — запись останавливается сама: файлу ещё нужно место, чтобы закрыться
const KEEP: u64 = 400 << 20;

/// первый кадр → картинка для уведомления
fn small(data: &[u8], fmt: Fmt, (w, h): (usize, usize)) -> Img {
    let (tw, th) = (crate::notify::THUMB_W as usize, crate::notify::THUMB_H as usize);
    // вписать целиком: поля прозрачные
    let k = (tw as f32 / w as f32).min(th as f32 / h as f32);
    let (sw, sh) = (((w as f32 * k) as usize).clamp(1, tw), ((h as f32 * k) as usize).clamp(1, th));
    let mut px = vec![0u32; sw * sh];
    for y in 0..sh {
        for x in 0..sw {
            let (sx, sy) = (x * w / sw, y * h / sh);
            let [r, g, b] = if fmt == Fmt::Gif {
                let p = &data[(sy * w + sx) * 4..];
                [p[2], p[1], p[0]]
            } else {
                let l = (data[sy * w + sx] as f32 - 16.0) * 1.164;
                let c = &data[w * h + sy / 2 * w + (sx & !1)..];
                let (u, v) = (c[0] as f32 - 128.0, c[1] as f32 - 128.0);
                [l + 1.793 * v, l - 0.213 * u - 0.533 * v, l + 2.112 * u].map(|c| c.clamp(0.0, 255.0) as u8)
            };
            px[y * sw + x] = 0xff000000 | (r as u32) << 16 | (g as u32) << 8 | b as u32;
        }
    }
    Img { w: sw as i32, h: sh as i32, px }
}

/// недописанный файл исчезает сам, чем бы запись ни кончилась
struct Part(PathBuf);

impl Drop for Part {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// вся запись от первого кадра до готового файла
pub fn run(plan: Plan, ctl: Arc<Ctl>, say: &dyn Fn(Note)) {
    match record(&plan, &ctl, say) {
        Ok(d) => say(Note::Done(Box::new(d))),
        Err(_) if ctl.cancelled() => say(Note::Cancelled),
        Err(e) => say(Note::Failed(e)),
    }
}

fn record(plan: &Plan, ctl: &Arc<Ctl>, say: &dyn Fn(Note)) -> Result<Done, String> {
    let text = |e: io::Error| e.to_string();
    let fmt = plan.fmt;
    let ffmpeg = yami_px::paths::find_exe("ffmpeg").ok_or_else(|| crate::i18n::tr("нужен ffmpeg (пакет ffmpeg)").to_string())?;
    let mut g = Grab::open(plan)?;
    let (w, h) = g.size(fmt);
    if w < 2 || h < 2 {
        return Err(crate::i18n::tr("область слишком маленькая").to_string());
    }
    let fps = if fmt == Fmt::Gif { plan.cfg.gif_fps.clamp(1, 50) } else { plan.cfg.rec_fps.clamp(1, 240) };
    let pic = Pic { w: w as u32, h: h as u32, fps, quality: enc::quality(&plan.cfg.rec_quality) };
    let want = plan.cfg.rec_encoder.as_str();
    let encoder: Enc = enc::choose(&ffmpeg, fmt, want, &pic).ok_or_else(|| crate::i18n::tr("этот ffmpeg не умеет такой формат").to_string())?;
    let dir = plan.cfg.rec_folder();
    std::fs::create_dir_all(&dir).map_err(text)?;
    if room(&dir) < KEEP {
        return Err(crate::i18n::tr("на диске почти нет места").to_string());
    }
    let to = dir.join(crate::snap::file_name(&plan.cfg.prefix)).with_extension(fmt.id());
    // рядом с готовым файлом: переезд — мгновенный. У гифки ещё и запись без потерь — в кэше
    let part = Part(dir.join(format!(".{}.{}.part", to.file_name().unwrap_or_default().to_string_lossy(), std::process::id())));
    let tmp = if fmt == Fmt::Gif { Some(Scratch::new()?) } else { None };
    let raw = tmp.as_ref().map_or(part.0.clone(), |t| t.0.join("raw.mkv"));
    let ears = if fmt == Fmt::Gif || yami_px::paths::find_exe("parec").is_none() { &[][..] } else { sources(&plan.cfg.rec_sound) };
    let job = Job { ffmpeg, fmt, enc: encoder, pic, tracks: ears.len(), turn: g.turn };
    let mut frame = vec![0u8; if fmt == Fmt::Gif { w * h * 4 } else { yuv::nv12_len(w, h) }];

    say(Note::Ready);
    while !ctl.go.load(Relaxed) && !ctl.ended() {
        nap(ctl, 1000);
    }
    if ctl.ended() {
        // остановили на отсчёте: записывать было нечего
        ctl.finish(CANCEL);
        return Err(String::new());
    }
    let mut proc = enc::start(&job, &raw).map_err(text)?;
    let Some(mut to_enc) = proc.child.stdin.take() else { return Err("ffmpeg".into()) };
    // SAFETY: свой дескриптор трубы; не вышло — останется обычный размер
    unsafe { libc::fcntl(to_enc.as_raw_fd(), libc::F_SETPIPE_SZ, 1 << 20) };
    to_enc.write_all(&mkv::header(&mkv::Spec { w: w as u32, h: h as u32, fps, raw: fmt.raw(), tracks: ears.len() })).map_err(text)?;
    let pipe = Arc::new(Mutex::new(Pipe { to: Some(to_enc), clock: Clock::default(), last: None, sent: vec![0; ears.len()] }));
    let heard: Vec<Ear> = ears.iter().enumerate().filter_map(|(i, s)| listen(&pipe, i, s)).collect();
    let r = shoot(&mut g, plan, ctl, &pipe, &mut frame, fps, (&dir, &raw), say);
    drop(heard);
    let (thumb, end, why) = match r {
        Ok(v) => v,
        Err(e) => {
            drop(pipe.lock().ok().and_then(|mut p| p.to.take()));
            // труба порвалась — причину знает кодировщик
            let own = if ctl.cancelled() { String::new() } else { proc.complaint() };
            return Err(if own.is_empty() { e } else { own });
        }
    };
    drop(g);
    say(Note::Saving(-1.0));
    drop(pipe.lock().ok().and_then(|mut p| p.to.take()));
    let cancel = || ctl.cancelled();
    proc.finish(&cancel)?;
    let secs = end as f64 / 1000.0;
    if fmt == Fmt::Gif {
        let last = std::cell::Cell::new(-1.0f32);
        let width = if turn_swaps(job.turn) { h } else { w };
        enc::gif(&job.ffmpeg, &raw, &part.0, &plan.cfg, (width as u32, secs), &cancel, &|k| {
            if k - last.get() >= 0.02 {
                last.set(k);
                say(Note::Saving(k));
            }
        })?;
    }
    if ctl.cancelled() {
        return Err(String::new());
    }
    let bytes = std::fs::metadata(&part.0).map_err(text)?.len();
    let path = enc::place(&part.0, &to).map_err(text)?;
    Ok(Done { path, thumb, secs, bytes, why })
}

fn turn_swaps(t: &str) -> bool {
    t.starts_with("transpose")
}

/// своя папка в кэше на время записи гифки: на диске, а не в памяти (/tmp бывает tmpfs)
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Result<Scratch, String> {
        use std::os::unix::fs::DirBuilderExt;
        let base = yami_px::paths::cache_dir().join("yami-shot");
        let mk = |p: &Path, all| std::fs::DirBuilder::new().recursive(all).mode(0o700).create(p).map_err(|e| e.to_string());
        mk(&base, true)?;
        // остатки записи, которую убили: её процесса уже нет
        for d in std::fs::read_dir(&base).into_iter().flatten().flatten() {
            let old = d.file_name().to_string_lossy().strip_prefix("rec-").and_then(|p| p.parse::<u32>().ok()).is_some_and(|p| !Path::new(&format!("/proc/{p}")).exists());
            if old {
                let _ = std::fs::remove_dir_all(d.path());
            }
        }
        let p = base.join(format!("rec-{}", std::process::id()));
        mk(&p, false)?;
        Ok(Scratch(p))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

type Shot = (Option<Img>, u64, Option<&'static str>);

/// кадры, пока не остановят
#[allow(clippy::too_many_arguments)]
fn shoot(g: &mut Grab, plan: &Plan, ctl: &Ctl, pipe: &Mutex<Pipe>, frame: &mut [u8], fps: u32, (dir, raw): (&Path, &Path), say: &dyn Fn(Note)) -> Result<Shot, String> {
    let fmt = plan.fmt;
    let size = g.size(fmt);
    let period = 1000 / fps.max(1) as u64;
    let limit = plan.cfg.rec_limit as u64 * 60_000;
    let lock = || pipe.lock().map_err(|_| "poisoned".to_string());
    let text = |e: io::Error| e.to_string();
    let mut thumb = None;
    let mut why = None;
    let mut misses = 0;
    let mut next = 0u64;
    let mut checked = Instant::now();
    'rec: while !ctl.ended() {
        if ctl.paused.load(Relaxed) {
            lock()?.clock.pause(now());
            while ctl.paused.load(Relaxed) && !ctl.ended() {
                nap(ctl, 60_000);
            }
            lock()?.clock.resume(now());
            continue;
        }
        let t = now();
        if t < next {
            nap(ctl, next - t);
            continue;
        }
        (g.st.done, g.st.ready, g.st.failed, g.st.dmg, g.st.shape) = (false, None, false, None, None);
        let f = ask(&g.mgr, &g.out, g.area, g.cursor, &g.queue.handle());
        let mut asked = false;
        while g.st.ready.is_none() && !g.st.failed {
            if g.st.done && !asked {
                if g.st.shape != Some(g.shape) {
                    // сменили разрешение или масштаб: у видео размер один, запись кончается целой
                    f.destroy();
                    why = Some("экран поменял размер");
                    break 'rec;
                }
                asked = true;
                // первый кадр — сразу, дальше — когда на экране что-то изменится
                if thumb.is_none() || wayland_client::Proxy::version(&f) < 2 {
                    f.copy(&g.buf);
                } else {
                    f.copy_with_damage(&g.buf);
                }
            }
            if let Err(e) = g.wait(ctl, 500) {
                f.destroy();
                if thumb.is_none() {
                    return Err(e);
                }
                eprintln!("yami-shot: capture: {e}");
                why = Some("экран пропал");
                break 'rec;
            }
            // экран стоит, а звук идёт: дорожки не должны ждать картинку
            let mut p = lock()?;
            if p.clock.start > 0 {
                let at = p.clock.at(now());
                for i in 0..p.sent.len() {
                    p.hush(i, at.saturating_sub(500)).map_err(text)?;
                }
                if limit > 0 && at >= limit {
                    drop(p);
                    ctl.finish(STOP);
                }
            }
            if checked.elapsed() > Duration::from_secs(2) {
                checked = Instant::now();
                if room(dir).min(raw.parent().map_or(u64::MAX, room)) < KEEP {
                    f.destroy();
                    why = Some("место на диске кончилось");
                    break 'rec;
                }
            }
            if ctl.ended() || ctl.paused.load(Relaxed) {
                f.destroy();
                continue 'rec;
            }
        }
        f.destroy();
        let Some(shown) = g.st.ready else {
            misses += 1;
            if misses > 20 {
                if thumb.is_none() {
                    return Err(crate::i18n::tr("композитор не отдал кадр").to_string());
                }
                why = Some("экран пропал");
                break;
            }
            nap(ctl, 50);
            continue;
        };
        misses = 0;
        let t = now();
        // отметка кадра — его показ на экране; композитор с другими часами — время получения
        let shown = if shown <= t && t - shown < 1000 { shown } else { t };
        g.take(fmt, frame, thumb.is_none());
        let mut p = lock()?;
        if thumb.is_none() {
            thumb = Some(small(frame, fmt, size));
            p.clock.start = shown.max(1);
            say(Note::Started);
        }
        p.frame(shown, frame).map_err(text)?;
        drop(p);
        next = if next + period > shown { next + period } else { shown + period };
    }
    if ctl.cancelled() {
        return Err(String::new());
    }
    if thumb.is_none() {
        ctl.finish(CANCEL);
        return Err(String::new());
    }
    // последний кадр ещё раз в самом конце: иначе хвост без движения пропал бы
    let mut p = lock()?;
    let t = now();
    let end = p.frame(t, frame).map_err(text)?;
    for i in 0..p.sent.len() {
        p.hush(i, end).map_err(text)?;
    }
    Ok((thumb, end, why))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pipe(tracks: usize) -> Pipe {
        Pipe { to: None, clock: Clock { start: 1000, ..Default::default() }, last: None, sent: vec![0; tracks] }
    }

    #[test]
    fn a_pause_leaves_no_trace_in_the_time_of_the_recording() {
        let mut c = Clock { start: 1000, ..Default::default() };
        assert_eq!(c.at(1500), 500);
        c.pause(2000);
        c.pause(2500); // повторное нажатие паузу не сдвигает
        assert_eq!(c.at(9000), 1000);
        c.resume(9000);
        assert_eq!(c.at(9100), 1100);
        c.resume(9500);
        assert_eq!(c.at(9500), 1500);
        assert_eq!(c.at(10), 0);
    }

    #[test]
    fn frame_marks_only_grow_and_silence_catches_up() {
        let mut p = pipe(1);
        assert_eq!([p.frame(1000, &[]).unwrap(), p.frame(1000, &[]).unwrap(), p.frame(900, &[]).unwrap(), p.frame(1100, &[]).unwrap()], [0, 1, 2, 100]);
        p.hush(0, 950).unwrap();
        assert_eq!(p.sent[0] / PCM_MS, 950);
        p.hush(0, 300).unwrap();
        assert_eq!(p.sent[0] / PCM_MS, 950, "time does not go back");
    }

    #[test]
    fn ten_bits_become_eight_in_the_right_order() {
        let v: u32 = 1023 << 20 | 512 << 10;
        let mut to = [0; 4];
        eight(&v.to_le_bytes(), &mut to, true);
        assert_eq!(to, [0, 128, 255, 255]);
        eight(&v.to_le_bytes(), &mut to, false);
        assert_eq!(to, [255, 128, 0, 255]);
    }

    #[test]
    fn the_thumbnail_keeps_the_shape_and_the_colour() {
        let (w, h) = (400, 100);
        let i = small(&[10, 20, 200, 255].repeat(w * h), Fmt::Gif, (w, h));
        assert_eq!((i.w, i.h, i.px[0]), (112, 28, 0xffc8140a));
        let mut yuv = vec![235u8; w * h];
        yuv.extend(vec![128u8; w * h / 2]);
        let i = small(&yuv, Fmt::Mp4, (w, h));
        assert!(i.px.iter().all(|p| p & 0xff > 250));
    }

    #[test]
    fn a_leftover_file_goes_away_and_a_cancel_beats_a_stop() {
        let dir = yami_px::paths::private_tmp("yami-cap").unwrap();
        let f = dir.join("x.part");
        std::fs::write(&f, b"x").unwrap();
        drop(Part(f.clone()));
        assert!(!f.exists());
        let _ = std::fs::remove_dir_all(&dir);
        let c = Ctl::new().unwrap();
        c.finish(CANCEL);
        c.finish(STOP);
        assert!(c.cancelled());
        let t = Instant::now();
        nap(&c, 5000); // пульт уже звал: сон не начинается
        assert!(t.elapsed().as_secs() < 2);
    }
}
