//! Color, corner radius, and border tokens for the Linux desktop pill & HUD,
//! mirrored 1:1 from `lib/theme/chronos_styles.dart`.

pub type Rgb = (f32, f32, f32);

pub const STYLES: &[&str] = &[
    "minimalSlate",
    "iosClean",
    "techOps",
    "warmStudio",
    "brutalist",
    "playful",
    "aurora",
    "highContrast",
];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PillPalette {
    pub text: Rgb,
    pub muted: Rgb,
    pub primary: Rgb,
    pub warning: Rgb,
    pub danger: Rgb,
    pub bg: Rgb,
    pub card: Rgb,
    pub line: Rgb,
    pub radius_sm: f32,
    pub radius_md: f32,
    pub border_width: f32,
    pub font_body: &'static str,
}

/// Returns the body font family for `style`, falling back to `"Inter"`
/// (`minimalSlate`) when `style` is empty or unrecognized.
pub fn font_body_for(style: &str) -> &'static str {
    match style {
        "minimalSlate" => "Inter",
        "iosClean" => "Manrope",
        "techOps" => "Geist",
        "warmStudio" => "Nunito",
        "brutalist" => "SpaceGrotesk",
        "playful" => "Fredoka",
        "aurora" => "Geist",
        "highContrast" => "AtkinsonHyperlegible",
        _ => "Inter",
    }
}

/// Short human-readable label for each curated style.
pub fn style_label(style: &str) -> &'static str {
    match style {
        "minimalSlate" => "Minimal",
        "iosClean" => "iOS Clean",
        "techOps" => "Tech Ops",
        "warmStudio" => "Warm Studio",
        "brutalist" => "Brutalist",
        "playful" => "Playful",
        "aurora" => "Aurora",
        "highContrast" => "Alto Contraste",
        _ => "Minimal",
    }
}

const fn rgb(hex: u32) -> Rgb {
    (
        ((hex >> 16) & 0xFF) as f32,
        ((hex >> 8) & 0xFF) as f32,
        (hex & 0xFF) as f32,
    )
}

// One row per (style, dark) pair. Kept on single lines with 0xRRGGBB literals
// so `test/theme/pill_palette_parity_test.dart` can verify exact Dart parity.
#[rustfmt::skip]
const PALETTES: &[(&str, bool, u32, u32, u32, u32, u32, u32, u32, u32, f32, f32, f32)] = &[
    // (style, dark, text, muted, primary, warning, danger, bg, card, line, radius_sm, radius_md, border_width)
    ("minimalSlate", false, 0x111827, 0x525866, 0x0F766E, 0xB45309, 0xDC2626, 0xFAFAFB, 0xFFFFFF, 0xE5E7EB,  6.0,  8.0, 1.0),
    ("minimalSlate", true,  0xF3F4F6, 0x9CA3AF, 0x2DD4BF, 0xFBBF24, 0xF87171, 0x0B0C0E, 0x14161B, 0x23262F,  6.0,  8.0, 1.0),
    ("iosClean",     false, 0x1C1C1E, 0x5C5C60, 0x0062CC, 0xA85500, 0xC91C17, 0xF2F2F7, 0xFFFFFF, 0xD1D1D6, 10.0, 16.0, 0.6),
    ("iosClean",     true,  0xFFFFFF, 0xAEAEB2, 0x3898FF, 0xFFB340, 0xFF6961, 0x000000, 0x1C1C1E, 0x38383A, 10.0, 16.0, 0.6),
    ("techOps",      false, 0x0F172A, 0x475569, 0x0369A1, 0xB45309, 0xBE123C, 0xF0F4F8, 0xFFFFFF, 0xCBD5E1,  4.0,  4.0, 1.0),
    ("techOps",      true,  0xF1F5F9, 0x94A3B8, 0x22D3EE, 0xFBBF24, 0xFB7185, 0x080C12, 0x121926, 0x24344D,  4.0,  4.0, 1.0),
    ("warmStudio",   false, 0x1C1917, 0x57534E, 0xB45309, 0xA16207, 0xB91C1C, 0xFAF7F2, 0xFFFFFF, 0xE4DDD1,  8.0, 12.0, 1.0),
    ("warmStudio",   true,  0xF5F5F4, 0xA8A29E, 0xF59E0B, 0xFBBF24, 0xF87171, 0x151311, 0x211E1A, 0x38322C,  8.0, 12.0, 1.0),
    ("brutalist",    false, 0x09090B, 0x3F3F46, 0x09090B, 0xB45309, 0xDC2626, 0xF4F1E8, 0xFFFFFF, 0x09090B,  0.0,  0.0, 2.0),
    ("brutalist",    true,  0xFAFAFA, 0xD4D4D8, 0xFDE047, 0xFBBF24, 0xFB7185, 0x09090B, 0x18181B, 0xFACC15,  0.0,  0.0, 2.0),
    ("playful",      false, 0x2E1065, 0x5B4B7A, 0x7C3AED, 0xB45309, 0xBE123C, 0xFFF8F3, 0xFFFFFF, 0xE2D4F0, 14.0, 20.0, 1.2),
    ("playful",      true,  0xFAF5FF, 0xC4B5FD, 0xC4B5FD, 0xFCD34D, 0xFDA4AF, 0x1A1426, 0x28203B, 0x4B3D6B, 14.0, 20.0, 1.2),
    ("aurora",       false, 0x11183C, 0x4B5580, 0x6D28D9, 0xB45309, 0xBE123C, 0xF3F4FC, 0xFFFFFF, 0xC7CEE8,  8.0, 12.0, 1.0),
    ("aurora",       true,  0xF1F5FF, 0xA5B4FC, 0xA78BFA, 0xFBBF24, 0xFB7185, 0x070B1A, 0x121A36, 0x2A386B,  8.0, 12.0, 1.0),
    ("highContrast", false, 0x000000, 0x262626, 0x0033CC, 0x7A3E00, 0x990000, 0xFFFFFF, 0xFFFFFF, 0x000000,  6.0,  8.0, 2.0),
    ("highContrast", true,  0xFFFFFF, 0xE5E5E5, 0x70C4FF, 0xFFD54F, 0xFF8A80, 0x000000, 0x0D0D0D, 0xFFFFFF,  6.0,  8.0, 2.0),
];

/// Returns the [PillPalette] for `style` and brightness (`dark`), falling back
/// to `"minimalSlate"` when `style` is empty or unrecognized.
pub fn palette(style: &str, dark: bool) -> PillPalette {
    let row = PALETTES
        .iter()
        .find(|r| r.0 == style && r.1 == dark)
        .or_else(|| PALETTES.iter().find(|r| r.0 == "minimalSlate" && r.1 == dark))
        .expect("minimalSlate palette must exist");

    PillPalette {
        text: rgb(row.2),
        muted: rgb(row.3),
        primary: rgb(row.4),
        warning: rgb(row.5),
        danger: rgb(row.6),
        bg: rgb(row.7),
        card: rgb(row.8),
        line: rgb(row.9),
        radius_sm: row.10,
        radius_md: row.11,
        border_width: row.12,
        font_body: font_body_for(row.0),
    }
}

/// Reads the persisted `ui_style` and `theme_mode` from the database and
/// returns the active [PillPalette] (`"light"` -> light; `"dark"`, `"system"`,
/// or empty -> dark).
pub fn current() -> PillPalette {
    if crate::db::try_get_conn().is_none() {
        return palette("minimalSlate", true);
    }
    let style = crate::db::get_ui_style();
    let mode = crate::db::get_theme_mode();
    let dark = mode.trim() != "light";
    palette(&style, dark)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_style_falls_back() {
        assert_eq!(palette("foo", true), palette("minimalSlate", true));
        assert_eq!(palette("foo", false), palette("minimalSlate", false));
        assert_eq!(palette("", true), palette("minimalSlate", true));
        assert_eq!(palette("", false), palette("minimalSlate", false));
    }

    #[test]
    fn light_and_dark_differ() {
        for &style in STYLES {
            assert_ne!(
                palette(style, false),
                palette(style, true),
                "light and dark palettes must differ for {style}"
            );
        }
    }

    #[test]
    fn all_eight_styles_present() {
        assert_eq!(STYLES.len(), 8);
        assert_eq!(PALETTES.len(), 16);
        let base_light = palette("minimalSlate", false);
        let base_dark = palette("minimalSlate", true);
        for &style in STYLES {
            if style != "minimalSlate" {
                assert_ne!(
                    palette(style, false),
                    base_light,
                    "{style} light should not fall back to minimalSlate"
                );
                assert_ne!(
                    palette(style, true),
                    base_dark,
                    "{style} dark should not fall back to minimalSlate"
                );
            }
        }
    }

    #[test]
    fn current_reads_db_style_and_theme_mode() {
        let _lock = crate::tests::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir().join(format!(
            "chronos_pill_theme_test_{}.db",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        crate::db::init_db(db_file.to_str().unwrap()).unwrap();

        // Defaults: ui_style = "" (minimalSlate), theme_mode = "dark"
        assert_eq!(current(), palette("minimalSlate", true));

        assert!(crate::db::set_ui_style("aurora"));
        assert!(crate::db::set_theme_mode("light"));
        assert_eq!(current(), palette("aurora", false));

        assert!(crate::db::set_theme_mode("system"));
        assert_eq!(current(), palette("aurora", true));

        assert!(crate::db::set_theme_mode("dark"));
        assert_eq!(current(), palette("aurora", true));

        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn font_body_mapped_for_all_styles() {
        let expected = [
            ("minimalSlate", "Inter"),
            ("iosClean", "Manrope"),
            ("techOps", "Geist"),
            ("warmStudio", "Nunito"),
            ("brutalist", "SpaceGrotesk"),
            ("playful", "Fredoka"),
            ("aurora", "Geist"),
            ("highContrast", "AtkinsonHyperlegible"),
        ];
        for (style, font) in expected {
            assert_eq!(palette(style, false).font_body, font, "{style} light");
            assert_eq!(palette(style, true).font_body, font, "{style} dark");
        }
        assert_eq!(palette("unknown", true).font_body, "Inter");
        assert_eq!(palette("", false).font_body, "Inter");
    }

    #[test]
    fn style_label_for_all_styles() {
        let mut seen = std::collections::HashSet::new();
        for &style in STYLES {
            let lbl = style_label(style);
            assert!(!lbl.is_empty(), "{style} must have a non-empty label");
            assert!(seen.insert(lbl), "duplicate style label {lbl}");
        }
        assert_eq!(style_label("unknown"), "Minimal");
    }
}
