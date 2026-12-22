#[derive(Clone, Copy)]
pub(super) struct Palette {
    pub(super) ink: u32,
    pub(super) muted: u32,
    pub(super) border: u32,
    pub(super) blue: u32,
    pub(super) wash: u32,
    pub(super) sidebar: u32,
    pub(super) surface: u32,
    pub(super) canvas: u32,
    pub(super) accent: u32,
}

pub(super) const LIGHT: Palette = Palette {
    ink: 0x19263b,
    muted: 0x52647a,
    border: 0xdfe5ec,
    blue: 0x175bc2,
    wash: 0xe6f0ff,
    sidebar: 0xf5f7fa,
    surface: 0xffffff,
    canvas: 0xf2f5f9,
    accent: 0x187564,
};

pub(super) const DARK: Palette = Palette {
    ink: 0xe7edf7,
    muted: 0xabc0d5,
    border: 0x354355,
    blue: 0x8fc0ff,
    wash: 0x203d61,
    sidebar: 0x141e2b,
    surface: 0x202d40,
    canvas: 0x111a27,
    accent: 0x75dac4,
};

pub(super) fn initials(sender: &str) -> String {
    use unicode_segmentation::UnicodeSegmentation as _;
    sender
        .split_whitespace()
        .filter_map(|word| {
            word.graphemes(true)
                .find(|cluster| cluster.chars().any(char::is_alphanumeric))
        })
        .take(2)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avatar_initials_keep_graphemes_and_skip_direction_marks() {
        assert_eq!(initials("نُور حمد"), "نُح");
        assert_eq!(initials("\u{200f}E\u{301}mile Doe"), "E\u{301}D");
    }
}
