// Что ставит `yami-shot install`: файлы, вшитые в бинарь, и вопросы к человеку (yami_px::install).

use yami_px::install::Spec;

pub const SPEC: Spec = Spec {
    name: "yami-shot",
    version: env!("CARGO_PKG_VERSION"),
    about: ["скриншоты и запись экрана в видео и GIF", "screenshots and screen recording to video and GIF", "capturas e gravação da tela em vídeo e GIF"], // i18n-ok
    deps: "grim, wl-clipboard; optional: ffmpeg (recording), pulseaudio utils (recording sound), tesseract, zbar, yami-files or zenity",
    assets: &[],
    choices: &[],
};
