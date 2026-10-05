//! The Mulberry mark, name and icons (`docs/branding/`), and the line drawings of the
//! frontend (`assets/drawings/`: the Library's television and the grease-pencil ring, both
//! sized for a 256x224 picture). The mark is a `ui::mark` sprite shown only where no game is;
//! the icons are embedded for the window (`icon::install`) and the exe (`build.rs`).

#![allow(dead_code)]

pub use crate::ui::mark::{parse_mark, Sprite, SPRITE};
use std::sync::OnceLock;

pub const NAME: &str = "Mulberry";
pub const WORDMARK: &str = "MULBERRY";
pub const SERIES: &str = "Fruit Basket · No. 8";
/// The number as the in-game panels set it (Silkscreen, no space).
pub const NUMBER: &str = "No.8";

pub const MARK_SVG: &str = include_str!("../../docs/branding/logo/mulberry-mark.svg");
pub const MARK_NIGHT_SVG: &str = include_str!("../../docs/branding/logo/mulberry-mark-night.svg");
/// `mulberry.ico`: 16 to 256 px entries.
pub const ICO: &[u8] = include_bytes!("../../docs/branding/icons/mulberry.ico");
pub const ICON_48_PNG: &[u8] = include_bytes!("../../docs/branding/icons/png/mulberry-icon-48.png");
pub const ICON_128_PNG: &[u8] = include_bytes!("../../docs/branding/icons/png/mulberry-icon-128.png");

/// The window icon (`icon::install`).
pub const ICON: crate::icon::Icon = crate::icon::Icon { ico: ICO, ico_name: "mulberry.ico", pngs: &[ICON_48_PNG, ICON_128_PNG], sprite: mark };

/// The Library's television (a 256x224 picture) and the Save states selection ring.
pub const TV_LIBRARY: &str = include_str!("../assets/drawings/tv-library.svg");
pub const PENCIL_RING: &str = include_str!("../assets/drawings/pencil-ring-snes.svg");
pub const PENCIL_RING_CENTRE: (f32, f32) = (160.0, 165.0);

/// Where the Library's television shows the picture and takes the cartridge.
pub const TV_PICTURE: (f32, f32) = (24.0, 72.0);
pub const TV_CART: (f32, f32) = (77.0, 0.0);

/// The paper mark, parsed once.
pub fn mark() -> &'static Sprite {
    static MARK: OnceLock<Sprite> = OnceLock::new();
    MARK.get_or_init(|| parse_mark(MARK_SVG))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::drawings::{self, Geometry};
    use crate::ui::mark::Px;
    use crate::ui::tokens::hex;

    #[test]
    fn the_sprite_png_is_the_parsed_mark() {
        let png = include_bytes!("../../docs/branding/logo/png/mulberry-sprite-16.png");
        let (w, h, argb) = crate::icon::decode_argb(png).expect("16 px sprite");
        assert_eq!((w, h), (16, 16));
        let want = mark().argb_paper();
        for i in 0..256 {
            if want[i] >> 24 == 0 {
                assert_eq!(argb[i] >> 24, 0, "cell {i} clear");
            } else {
                assert_eq!(argb[i], want[i], "cell {i}");
            }
        }
        assert!(mark().count(Px::Red) > 0, "seeds");
        assert!(mark().count(Px::Ink) > 0);
    }

    #[test]
    fn night_mark_keeps_the_outline_and_seeds() {
        let day = mark();
        let night = parse_mark(MARK_NIGHT_SVG);
        for i in 0..SPRITE * SPRITE {
            if day.px[i] == Px::Red {
                assert_eq!(night.px[i], Px::Red, "cell {i}");
            }
        }
        let tex = crate::pixels::mark_night(day);
        assert_eq!(tex.iter().filter(|t| **t == crate::pixels::RED).count(), day.count(Px::Red));
    }

    #[test]
    fn icon_bytes_are_an_ico_of_pngs() {
        assert_eq!(&ICO[0..4], &[0, 0, 1, 0]);
        let n = u16::from_le_bytes([ICO[4], ICO[5]]) as usize;
        assert!(n >= 4, "{n} entries");
        assert_eq!(&ICON_48_PNG[..4], b"\x89PNG");
        assert_eq!(&ICON_128_PNG[..4], b"\x89PNG");
        let buf = crate::icon::net_wm_icon(&ICON);
        assert_eq!((buf[0], buf[1]), (48, 48));
    }

    #[test]
    fn tv_drawing_holds_a_256x224_picture() {
        let d = drawings::parse(TV_LIBRARY);
        assert_eq!((d.width, d.height), (436.0, 320.0));
        assert!(d.shapes.iter().any(|s| s.stroke == Some(hex(0xC8322A))), "the selection ring");
        let Geometry::Rect { x, y, w, h, .. } = d.shapes[1].geom else { panic!("bezel") };
        let (px, py) = TV_PICTURE;
        assert!(x < px && y < py && x + w > px + 256.0 && y + h > py + 224.0);
        let r = drawings::parse(PENCIL_RING);
        assert_eq!(r.shapes.len(), 1);
        assert_eq!(r.shapes[0].stroke_width, 3.5);
    }
}
