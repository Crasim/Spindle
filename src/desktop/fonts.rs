//! Share immutable font bytes across windows, DPI changes and the activity monitor.
use eframe::egui::{self, FontData, FontDefinitions, FontFamily};
use std::{path::PathBuf, sync::OnceLock};

pub(super) fn licenses(ui: &mut egui::Ui) {
    for (name, license) in [
        (
            "Noto Emoji",
            include_str!("../../assets/fonts/notoemoji-OFL.txt"),
        ),
        (
            "Noto Sans Symbols",
            include_str!("../../assets/fonts/notosanssymbols-OFL.txt"),
        ),
        (
            "Noto Sans Symbols 2",
            include_str!("../../assets/fonts/notosanssymbols2-OFL.txt"),
        ),
        (
            "Noto Sans Math",
            include_str!("../../assets/fonts/notosansmath-OFL.txt"),
        ),
        (
            "Noto Music",
            include_str!("../../assets/fonts/notomusic-OFL.txt"),
        ),
    ] {
        ui.collapsing(name, |ui| {
            ui.label(license);
        });
    }
}

fn system_fonts() -> Vec<(String, Vec<u8>)> {
    #[cfg(windows)]
    let base = std::env::var_os("WINDIR").map(|d| PathBuf::from(d).join("Fonts"));
    #[cfg(windows)]
    let choices: &[&[&str]] = &[
        &["segoeui.ttf"],
        &["georgia.ttf"],
        &["seguisym.ttf"],
        &["seguiemj.ttf"],
        &[
            "msyh.ttc",
            "msjh.ttc",
            "YuGothR.ttc",
            "msgothic.ttc",
            "simsun.ttc",
        ],
        &["malgun.ttf"],
        &["simsunb.ttf"],
        &["seguihis.ttf"],
        &["Nirmala.ttf"],
        &["LeelawUI.ttf"],
    ];
    #[cfg(target_os = "android")]
    let base = Some(PathBuf::from("/system/fonts"));
    #[cfg(target_os = "android")]
    let choices: &[&[&str]] = &[
        &[
            "NotoSansCJK-Regular.ttc",
            "NotoSerifCJK-Regular.ttc",
            "DroidSansFallback.ttf",
        ],
        &["NotoSansArabic-Regular.ttf", "NotoNaskhArabic-Regular.ttf"],
        &["NotoSansHebrew-Regular.ttf"],
        &["NotoSansThai-Regular.ttf"],
        &["NotoSansDevanagari-Regular.ttf"],
        &["NotoSansArmenian-Regular.ttf"],
        &["NotoSansGeorgian-Regular.ttf"],
        &["NotoSans-Regular.ttf", "Roboto-Regular.ttf"],
    ];
    #[cfg(not(any(windows, target_os = "android")))]
    let base = Some(PathBuf::from("/usr/share/fonts"));
    #[cfg(not(any(windows, target_os = "android")))]
    let choices: &[&[&str]] = &[
        &[
            "truetype/dejavu/DejaVuSans.ttf",
            "dejavu/DejaVuSans.ttf",
            "TTF/DejaVuSans.ttf",
        ],
        &[
            "opentype/noto/NotoSansCJK-Regular.ttc",
            "noto-cjk/NotoSansCJK-Regular.ttc",
            "google-noto-sans-cjk-fonts/NotoSansCJK-Regular.ttc",
            "truetype/wqy/wqy-zenhei.ttc",
            "truetype/droid/DroidSansFallbackFull.ttf",
        ],
        &[
            "truetype/noto/NotoSans-Regular.ttf",
            "noto/NotoSans-Regular.ttf",
        ],
        &[
            "truetype/noto/NotoSansThai-Regular.ttf",
            "noto/NotoSansThai-Regular.ttf",
        ],
        &[
            "truetype/noto/NotoSansDevanagari-Regular.ttf",
            "noto/NotoSansDevanagari-Regular.ttf",
        ],
        &[
            "truetype/noto/NotoSansArabic-Regular.ttf",
            "noto/NotoSansArabic-Regular.ttf",
        ],
    ];
    let Some(base) = base.filter(|p| p.is_absolute()) else {
        return Vec::new();
    };
    choices
        .iter()
        .filter_map(|alternatives| {
            alternatives.iter().find_map(|name| {
                let data = std::fs::read(base.join(name)).ok()?;
                // egui panics on an invalid optional face, including damaged collections.
                ab_glyph::FontRef::try_from_slice(&data).ok()?;
                Some((name.to_string(), data))
            })
        })
        .collect()
}

fn definitions(system: &'static [(String, Vec<u8>)]) -> (FontDefinitions, FontFamily) {
    let mut fonts = FontDefinitions::default();
    let mut add = |name: &str, bytes: &'static [u8]| {
        fonts
            .font_data
            .insert(name.into(), FontData::from_static(bytes).into());
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            let order = fonts.families.get_mut(&family).unwrap();
            match name {
                "segoeui.ttf" if family == FontFamily::Proportional => order.insert(0, name.into()),
                "georgia.ttf" => {}
                _ => order.push(name.into()),
            }
        }
    };
    add(
        "Noto Emoji",
        include_bytes!("../../assets/fonts/NotoEmoji.ttf"),
    );
    add(
        "Noto Symbols",
        include_bytes!("../../assets/fonts/NotoSansSymbols.ttf"),
    );
    add(
        "Noto Symbols 2",
        include_bytes!("../../assets/fonts/NotoSansSymbols2-Regular.ttf"),
    );
    add(
        "Noto Math",
        include_bytes!("../../assets/fonts/NotoSansMath-Regular.ttf"),
    );
    add(
        "Noto Music",
        include_bytes!("../../assets/fonts/NotoMusic-Regular.ttf"),
    );
    for (name, bytes) in system {
        add(name, bytes);
    }
    let mut heading = FontFamily::Proportional;
    if fonts.font_data.contains_key("georgia.ttf") {
        let mut names = fonts.families[&heading].clone();
        names.insert(0, "georgia.ttf".into());
        heading = FontFamily::Name("Spindle display".into());
        fonts.families.insert(heading.clone(), names);
    }
    (fonts, heading)
}

pub(super) fn install(ctx: &egui::Context) -> FontFamily {
    static SYSTEM: OnceLock<Vec<(String, Vec<u8>)>> = OnceLock::new();
    let (fonts, heading) = definitions(SYSTEM.get_or_init(system_fonts));
    ctx.set_fonts(fonts);
    heading
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn extended_unicode_in_chat_code_and_titles() {
        for installed in [false, true] {
            let ctx = egui::Context::default();
            let heading = if installed {
                install(&ctx)
            } else {
                let (defs, heading) = definitions(&[]);
                ctx.set_fonts(defs);
                heading
            };
            let _ = ctx.run(Default::default(), |ctx| {
                ctx.fonts(|fonts| {
                    for family in [
                        FontFamily::Monospace,
                        FontFamily::Proportional,
                        heading.clone(),
                    ] {
                        let font = egui::FontId::new(16., family);
                        for ch in "ñΩЖ→±✓♠∑𝔸𝛼𝄞🫠🧵🚀".chars() {
                            assert!(
                                fonts.has_glyph(&font, ch),
                                "{font:?} missing {ch} with system={installed}"
                            );
                        }
                        assert_eq!(fonts.glyph_width(&font, '\u{fe0f}'), 0.);
                        #[cfg(windows)]
                        if installed
                            && PathBuf::from(std::env::var_os("WINDIR").unwrap())
                                .join("Fonts/msyh.ttc")
                                .exists()
                        {
                            assert!(fonts.has_glyphs(&font, "中文あいう"));
                        }
                    }
                })
            });
        }
    }
}
