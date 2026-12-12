//! The system UI font, regular and semibold: Segoe UI, Ubuntu or DejaVu, whichever exists.

use ab_glyph::FontVec;

use crate::i18n::t;

pub struct Fonts {
    pub regular: FontVec,
    pub bold: FontVec,
}

const REGULAR: [&str; 3] = [
    r"C:\Windows\Fonts\segoeui.ttf",
    "/usr/share/fonts/truetype/ubuntu/Ubuntu-R.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
];
const BOLD: [&str; 3] = [
    r"C:\Windows\Fonts\seguisb.ttf",
    // Medium is barely heavier than Regular next to Segoe Semibold: Bold reads like them
    "/usr/share/fonts/truetype/ubuntu/Ubuntu-B.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
];

fn open(list: &[&str]) -> Option<FontVec> {
    list.iter().find_map(|file| FontVec::try_from_vec(std::fs::read(file).ok()?).ok())
}

impl Fonts {
    pub fn load() -> Fonts {
        let missing = || panic!("{}", t("error.no_font"));
        Fonts { regular: open(&REGULAR).unwrap_or_else(missing), bold: open(&BOLD).or_else(|| open(&REGULAR)).unwrap_or_else(missing) }
    }
}
