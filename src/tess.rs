// Языки для tesseract: какие нужны этому человеку, какие стоят в системе и откуда взять остальные.
// Пакетов с языками обычно ставят один — английский, и русский текст выходит латинским мусором.
// Недостающее скачивается один раз, без sudo, в ~/.local/share/yami/tessdata — из официального
// tessdata_fast, выпуск 4.1.0; размер и sha256 вшиты сюда, не сошлись — файл не берётся.
// i18n: inline pairs

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Script {
    Lat,
    Cyr,
}

pub struct Pack {
    /// имя в tesseract
    pub code: &'static str,
    /// язык шелла и системы, которому он нужен
    ui: &'static str,
    pub script: Script,
    pub size: u64,
    sha: &'static str,
}

const fn pack(code: &'static str, ui: &'static str, script: Script, size: u64, sha: &'static str) -> Pack {
    Pack { code, ui, script, size, sha }
}

/// все языки, на которых говорит yami
pub const PACKS: [Pack; 8] = [
    pack("eng", "en", Script::Lat, 4_113_088, "7d4322bd2a7749724879683fc3912cb542f19906c83bcc1a52132556427170b2"),
    pack("rus", "ru", Script::Cyr, 3_861_738, "e16e5e036cce1d9ec2b00063cf8b54472625b9e14d893a169e2b0dedeb4df225"),
    pack("ukr", "uk", Script::Cyr, 3_825_102, "d59e53e2bded32f4445f124b4b00240fcac7e8044c003ab822ccb94f0b3db59b"),
    pack("por", "pt", Script::Lat, 1_982_756, "c4932b937207a9514b7514d518b931a99938c02a28a5a5a553f8599ed58b7deb"),
    pack("spa", "es", Script::Lat, 2_294_433, "6f2e04d02774a18f01bed44b1111f2cd7f3ba7ac9dc4373cd3f898a40ea6b464"),
    pack("deu", "de", Script::Lat, 1_525_436, "19d219bbb6672c869d20a9636c6816a81eb9a71796cb93ebe0cb1530e2cdb22d"),
    pack("fra", "fr", Script::Lat, 1_130_365, "ced037562e8c80c13122dece28dd477d399af80911a28791a66a63ac1e3445ca"),
    pack("pol", "pl", Script::Lat, 4_765_518, "c4476cdbc0e33d898d32345122b7be1cbf85ace15f920f06c7714756e1ef79b2"),
];

const URL: &str = "https://raw.githubusercontent.com/tesseract-ocr/tessdata_fast/4.1.0";

pub fn by_code(code: &str) -> Option<&'static Pack> {
    PACKS.iter().find(|p| p.code == code)
}

/// языки человека: английский всегда (команды, имена), дальше язык шелла и язык системы. К украинскому —
/// и русский: на одном экране они встречаются вместе
fn wanted_for(ui: &str, env: &[String]) -> Vec<&'static Pack> {
    let two = |s: &str| s.get(..2).unwrap_or("").to_lowercase();
    let mut want = vec!["en".to_string(), two(ui)];
    want.extend(env.iter().map(|s| two(s)));
    if want.iter().any(|w| w == "uk") {
        want.push("ru".into());
    }
    let mut v: Vec<&'static Pack> = PACKS.iter().filter(|p| want.iter().any(|w| w == p.ui)).collect();
    // при равной уверенности tesseract верит языку, названному раньше
    v.sort_by_key(|p| want.iter().position(|w| w == p.ui));
    v
}

pub fn wanted() -> Vec<&'static Pack> {
    let env: Vec<String> = ["LC_ALL", "LC_MESSAGES", "LANG"].iter().filter_map(|k| std::env::var(k).ok()).collect();
    wanted_for(crate::i18n::code(), &env)
}

/// своя папка языков
fn own_dir() -> PathBuf {
    yami_px::paths::data_dir().join("yami/tessdata")
}

fn file(dir: &Path, code: &str) -> PathBuf {
    dir.join(format!("{code}.traineddata"))
}

/// что стоит в системе: папка и языки (`tesseract --list-langs`; папка — в кавычках первой строки)
fn system() -> (Option<PathBuf>, Vec<String>) {
    let out = Command::new("tesseract").arg("--list-langs").stdin(Stdio::null()).stderr(Stdio::null()).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    parse_list(&out)
}

fn parse_list(out: &str) -> (Option<PathBuf>, Vec<String>) {
    let dir = out.lines().next().and_then(|l| l.split('"').nth(1)).map(PathBuf::from);
    (dir, out.lines().skip(1).map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect())
}

/// готовый набор: языки и папка для --tessdata-dir (None — системной хватает)
pub struct Set {
    pub langs: Vec<&'static Pack>,
    pub dir: Option<PathBuf>,
}

impl Set {
    /// языки одного письма через «+», как их ждёт tesseract
    pub fn of(&self, s: Script) -> String {
        self.langs.iter().filter(|p| p.script == s).map(|p| p.code).collect::<Vec<_>>().join("+")
    }
    pub fn all(&self) -> String {
        self.langs.iter().map(|p| p.code).collect::<Vec<_>>().join("+")
    }
}

/// из нужных — те, что есть. tesseract берёт языки из одной папки: если хоть один скачан в свою, системные
/// ложатся туда ссылками
pub fn ready(want: &[&'static Pack]) -> Set {
    let (sys_dir, sys) = system();
    let own = own_dir();
    let in_own = |p: &Pack| file(&own, p.code).is_file();
    if want.iter().all(|p| sys.iter().any(|s| s == p.code)) || !want.iter().any(|p| in_own(p)) {
        return Set { langs: want.iter().filter(|p| sys.iter().any(|s| s == p.code)).copied().collect(), dir: None };
    }
    for p in want.iter().filter(|p| !in_own(p) && sys.iter().any(|s| s == p.code)) {
        let (Some(from), to) = (sys_dir.as_ref().map(|d| file(d, p.code)), file(&own, p.code)) else { continue };
        // прежняя ссылка могла повиснуть: пакет сменил папку
        let _ = std::fs::remove_file(&to);
        let _ = std::os::unix::fs::symlink(from, &to);
    }
    Set { langs: want.iter().filter(|p| in_own(p)).copied().collect(), dir: Some(own) }
}

/// нужные языки, которых нет нигде
pub fn missing(want: &[&'static Pack]) -> Vec<&'static Pack> {
    let sys = system().1;
    let own = own_dir();
    want.iter().filter(|p| !sys.iter().any(|s| s == p.code) && !file(&own, p.code).is_file()).copied().collect()
}

/// скачать; true — все на месте. Файл появляется под своим именем только проверенным
pub fn fetch(packs: &[&'static Pack]) -> bool {
    let own = own_dir();
    if std::fs::create_dir_all(&own).is_err() {
        return false;
    }
    std::thread::scope(|s| {
        let hs: Vec<_> = packs.iter().map(|p| s.spawn(|| fetch_one(&own, p))).collect();
        hs.into_iter().all(|h| h.join().unwrap_or(false))
    })
}

fn fetch_one(dir: &Path, p: &Pack) -> bool {
    let tmp = dir.join(format!(".{}.{}", p.code, std::process::id()));
    let ok = Command::new("curl")
        .args(["-fsSL", "--proto", "=https", "--proto-redir", "=https", "--retry", "2", "--connect-timeout", "10", "--max-time", "300"])
        .args(["--max-filesize", &(p.size + 1).to_string(), "-o"])
        .arg(&tmp)
        .arg(format!("{URL}/{}.traineddata", p.code))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    let good = ok && std::fs::metadata(&tmp).is_ok_and(|m| m.len() == p.size) && sha256(&tmp).as_deref() == Some(p.sha);
    // rename поверх: повисшая ссылка на системный файл не мешает
    if good && std::fs::rename(&tmp, file(dir, p.code)).is_ok() {
        return true;
    }
    let _ = std::fs::remove_file(&tmp);
    false
}

fn sha256(p: &Path) -> Option<String> {
    let o = Command::new("sha256sum").arg("--").arg(p).stdin(Stdio::null()).stderr(Stdio::null()).output().ok().filter(|o| o.status.success())?;
    // путь с обратной косой чертой sha256sum помечает «\» в начале строки
    String::from_utf8_lossy(&o.stdout).trim_start_matches('\\').split_whitespace().next().map(str::to_string)
}

/// «русский, украинский · 7,7 МБ» — для уведомления
pub fn describe(packs: &[&'static Pack]) -> String {
    let names = packs.iter().map(|p| yami_px::i18n::name(if p.ui == "pt" { "pt-BR" } else { p.ui })).collect::<Vec<_>>().join(", ");
    let mb = packs.iter().map(|p| p.size).sum::<u64>() as f64 / 1e6;
    crate::tf!("{} · {:.1} МБ", "{} · {:.1} MB", "{} · {:.1} MB", names, mb)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn codes(v: Vec<&'static Pack>) -> Vec<&'static str> {
        v.iter().map(|p| p.code).collect()
    }

    #[test]
    fn languages_follow_the_person() {
        assert_eq!(codes(wanted_for("en", &[])), ["eng"]);
        assert_eq!(codes(wanted_for("en", &["ru_RU.UTF-8".into()])), ["eng", "rus"]);
        assert_eq!(codes(wanted_for("uk", &["C.UTF-8".into()])), ["eng", "ukr", "rus"]);
        assert_eq!(codes(wanted_for("pt-BR", &[])), ["eng", "por"]);
        assert_eq!(codes(wanted_for("", &["".into()])), ["eng"]);
    }

    #[test]
    fn the_list_of_installed_languages_is_read() {
        let (d, l) = parse_list("List of available languages in \"/usr/share/tessdata/\" (2):\neng\nosd\n");
        assert_eq!(d.as_deref(), Some(Path::new("/usr/share/tessdata/")));
        assert_eq!(l, ["eng", "osd"]);
        assert!(parse_list("").1.is_empty());
    }

    #[test]
    fn sets_split_by_script() {
        let s = Set { langs: wanted_for("uk", &["pl_PL".into()]), dir: None };
        assert_eq!((s.of(Script::Lat), s.of(Script::Cyr)), ("eng+pol".into(), "ukr+rus".into()));
        assert!(PACKS.iter().all(|p| p.sha.len() == 64));
    }
}
