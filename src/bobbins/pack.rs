//! Portable, data-only templates. Never deserialize a profile, a run, or a path from a pack.
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::io::{Cursor, Read, Write};

pub(crate) const MAX_ASSIGNMENTS: usize = 8;
const MIB: usize = 1024 * 1024;
const MAX_PACK: usize = 9 * MIB;
const MAX_PNG: usize = 6 * MIB;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    #[serde(default,skip_serializing_if="crate::requirements::List::is_empty")]
    requirements:crate::requirements::List,
    #[serde(default,skip_serializing_if="String::is_empty")]
    checklist_id:String,
    version: u32,
    name: String,
    purpose: String,
    #[serde(default)]
    instructions: String,
    avatar: Avatar,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sigil: Option<Badge>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    motion: Option<bool>,
    #[serde(default)]
    assignments: Vec<Starter>,
}

/// A portable visual preset, independent of installed models and lineage.
#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct Badge {
    kernel: sigil::Kernel,
    role: sigil::Role,
    rank: sigil::Rank,
    border: sigil::Outline,
    geometry: Option<sigil::Outline>,
    ticks: sigil::Ticks,
    color: usize,
    seed: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    motion_seed: Option<u64>,
    lines: Option<[sigil::Line; 6]>,
    directions: Option<[sigil::Direction; 6]>,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
enum Avatar {
    Builtin {
        form: Form,
    },
    Symbol {
        picture: Picture,
        color: usize,
        shell: sigil::Shell,
    },
    Portrait {
        png: String,
    },
    Sheet {
        png: String,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Starter {
    title: String,
    prompt: String,
    done: String,
}

fn read_file(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let file = std::fs::File::open(path).context("Could not open the selected file.")?;
    ensure!(file.metadata()?.is_file(), "Choose a regular file.");
    let mut bytes = Vec::new();
    file.take((limit + 1) as u64).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= limit,
        "File exceeds the {} MiB limit.",
        limit / MIB
    );
    Ok(bytes)
}

fn decode_png(bytes: &[u8], sheet: bool) -> Result<image::RgbaImage> {
    ensure!(
        bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "Choose PNG artwork."
    );
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(if sheet { 3072 } else { 2048 });
    limits.max_image_height = Some(if sheet { 1024 } else { 2048 });
    limits.max_alloc = Some(64 * MIB as u64);
    reader.limits(limits);
    let bitmap = reader
        .decode()
        .context("Invalid or oversized PNG.")?
        .into_rgba8();
    let (w, h) = bitmap.dimensions();
    if sheet {
        ensure!(
            w % 6 == 0 && (64..=512).contains(&(w / 6)) && (h == w / 6 || h == w / 3),
            "Use six columns and one or two rows of square cells, 64–512 px per cell."
        );
    } else {
        ensure!(
            w == h && (64..=2048).contains(&w),
            "Use a square portrait, 64–2048 px."
        );
    }
    let size = if sheet { w / 6 } else { w };
    for row in 0..h / size {
        for col in 0..w / size {
            ensure!(
                (row * size..(row + 1) * size)
                    .any(|y| (col * size..(col + 1) * size).any(|x| bitmap.get_pixel(x, y)[3] > 0)),
                "Empty artwork in row {}, column {}.",
                row + 1,
                col + 1
            );
        }
    }
    Ok(bitmap)
}

pub(crate) fn import_sheet(path: &Path) -> Result<String> {
    store_png(&decode_png(&read_file(path, MAX_PNG)?, true)?)
}

pub(crate) fn load_sheet(hash: &str) -> Result<image::RgbaImage> {
    // The local re-encoding of a 3072 × 1024 RGBA atlas can exceed the input limit.
    decode_png(&read_file(&avatar_path(hash)?, 16 * MIB)?, true)
}

fn parse(bytes: &[u8]) -> Result<(Draft, Vec<AssignmentDraft>, Option<image::RgbaImage>)> {
    ensure!(bytes.len() <= MAX_PACK, "Choose a Bobbin file up to 9 MiB.");
    let pack: Manifest = serde_json::from_slice(bytes).context("Invalid Bobbin template.")?;
    ensure!(
        pack.version == 1,
        "This version of Spindle supports Bobbin format 1."
    );
    ensure!(
        pack.assignments.len() <= MAX_ASSIGNMENTS,
        "Include at most eight assignments."
    );
    ensure!(pack.checklist_id.is_empty() || crate::requirements::valid_id(&pack.checklist_id),"Invalid checklist ID");
    let mut draft = Draft {
        requirements:pack.requirements,
        checklist_id:pack.checklist_id,
        name: pack.name,
        purpose: pack.purpose,
        instructions: pack.instructions,
        ..Default::default()
    };
    validate_identity(&mut draft)?;
    let mut tasks = Vec::new();
    for starter in pack.assignments {
        let task = AssignmentDraft {
            title: starter.title,
            prompt: starter.prompt,
            done: starter.done,
        };
        validate_assignment(&task)?;
        tasks.push(task);
    }
    let decode = |encoded: String, sheet: bool| -> Result<_> {
        let data = STANDARD
            .decode(encoded)
            .context("Use standard Base64 PNG data without a data URL prefix.")?;
        ensure!(data.len() <= MAX_PNG, "Keep the PNG at or below 6 MiB.");
        decode_png(&data, sheet)
    };
    draft.sigil.motion = pack.motion.unwrap_or(true);
    if let Some(b) = pack.sigil {
        ensure!(b.color < 6, "Choose a sigil color from 0 to 5.");
        draft.sigil_badge = true;
        draft.color = b.color;
        let mark = &mut draft.sigil;
        mark.kernel = b.kernel;
        mark.role = b.role;
        mark.rank = b.rank;
        mark.border = b.border;
        mark.geometry = b.geometry.unwrap_or(sigil::Outline::Circle);
        mark.ticks = b.ticks;
        mark.seed = b.seed;
        mark.motion_seed = b.motion_seed.unwrap_or_default();
        if let Some(lines) = b.lines {
            mark.lines = lines;
        }
        if let Some(directions) = b.directions {
            mark.directions = directions;
        }
        mark.validate()?;
    }
    let image = match pack.avatar {
        Avatar::Symbol {
            picture,
            color,
            shell,
        } => {
            ensure!(
                !matches!(picture, Picture::Sheet | Picture::Companion) && color < 6,
                "Invalid symbol avatar."
            );
            draft.picture = picture;
            draft.sigil.shell = shell;
            draft.color = color;
            if picture.uses_sigil() {
                draft.sigil_badge = false;
            }
            None
        }
        Avatar::Builtin { form } => {
            draft.picture = Picture::Companion;
            draft.form = form;
            None
        }
        Avatar::Sheet { png } => {
            draft.picture = Picture::Sheet;
            Some(decode(png, true)?)
        }
        Avatar::Portrait { png } => Some(image::imageops::resize(
            &decode(png, false)?,
            256,
            256,
            image::imageops::FilterType::Lanczos3,
        )),
    };
    Ok((draft, tasks, image))
}

/// The editor reviews the imported settings before the normal Save command.
/// Only sanitized artwork goes into the same local cache as a manual upload.
pub(crate) fn import(path: &Path) -> Result<(Draft, Vec<AssignmentDraft>)> {
    prepare(&read_file(path, MAX_PACK)?)
}

fn prepare(bytes: &[u8]) -> Result<(Draft, Vec<AssignmentDraft>)> {
    let (mut draft, tasks, image) = parse(bytes)?;
    if let Some(image) = image {
        draft.avatar = Some(store_png(&image)?);
    }
    Ok((draft, tasks))
}

/// Compiled into Spindle. No template paths, network requests, or file picker at runtime.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Preset {
    Forge,
    Mallow,
    Orbit,
    Bastion,
}

impl Preset {
    pub const CHOICES: [(Self, &str); 4] = [
        (Self::Forge, "Forge · Workshop"),
        (Self::Mallow, "Mallow · Reading"),
        (Self::Orbit, "Orbit · Release planning"),
        (Self::Bastion, "Bastion · Review"),
    ];

    pub fn start(
        self,
        model: String,
        project: Option<PathBuf>,
    ) -> Result<(Draft, Vec<AssignmentDraft>)> {
        let bytes: &[u8] = match self {
            Self::Forge => include_bytes!("../../docs/bobbin-kit/forge.bobbin.json"),
            Self::Mallow => include_bytes!("../../docs/bobbin-kit/mallow.bobbin.json"),
            Self::Orbit => include_bytes!("../../docs/bobbin-kit/orbit.bobbin.json"),
            Self::Bastion => include_bytes!("../../docs/bobbin-kit/bastion.bobbin.json"),
        };
        let (mut draft, tasks) = prepare(bytes)?;
        draft.model = model;
        draft.project = project;
        draft.continuity = true;
        Ok((draft, tasks))
    }
}

/// Serialize an allowlist of editable fields. A profile, run or model configuration
/// must never be serialized as part of a share file.
pub(crate) fn export(draft: &Draft, assignments: &[AssignmentDraft]) -> Result<Vec<u8>> {
    ensure!(
        assignments.len() <= MAX_ASSIGNMENTS,
        "Choose up to eight assignments."
    );
    let mark = &draft.sigil;
    let avatar = if let Some(hash) = &draft.avatar {
        let bytes =
            read_file(&avatar_path(hash)?, 16 * MIB).context("Could not read the saved avatar.")?;
        let sheet = draft.picture == Picture::Sheet;
        let img = decode_png(&bytes, sheet)?;
        // Re-encode pixels only, omitting source metadata and trailing bytes.
        let mut data = Vec::new();
        use image::codecs::png::{CompressionType, FilterType, PngEncoder};
        img.write_with_encoder(PngEncoder::new_with_quality(
            &mut data,
            CompressionType::Best,
            FilterType::Adaptive,
        ))?;
        ensure!(
            data.len() <= MAX_PNG,
            "Artwork exceeds 6 MiB. Use a smaller pose sheet to share this Bobbin."
        );
        let png = STANDARD.encode(data);
        if sheet {
            Avatar::Sheet { png }
        } else {
            Avatar::Portrait { png }
        }
    } else if draft.picture == Picture::Companion {
        Avatar::Builtin { form: draft.form }
    } else {
        Avatar::Symbol {
            picture: draft.picture,
            color: draft.color,
            shell: mark.shell,
        }
    };
    let pack = Manifest {
        requirements:draft.requirements.clone(),
        checklist_id:draft.checklist_id.clone(),
        version: 1,
        name: draft.name.clone(),
        purpose: draft.purpose.clone(),
        instructions: draft.instructions.clone(),
        avatar,
        motion: (!mark.motion).then_some(false),
        sigil: draft.shows_sigil().then_some(Badge {
            kernel: mark.kernel,
            role: mark.role,
            rank: mark.rank,
            border: mark.border,
            geometry: Some(mark.geometry),
            ticks: mark.ticks,
            color: draft.color,
            seed: mark.seed,
            motion_seed: (mark.motion_seed != 0).then_some(mark.motion_seed),
            lines: Some(mark.lines),
            directions: Some(mark.directions),
        }),
        assignments: assignments
            .iter()
            .map(|a| Starter {
                title: a.title.clone(),
                prompt: a.prompt.clone(),
                done: a.done.clone(),
            })
            .collect(),
    };
    let bytes = serde_json::to_vec_pretty(&pack)?;
    parse(&bytes).context("This Bobbin cannot be shared yet")?;
    Ok(bytes)
}

pub(crate) fn write_export(path: &Path, data: &[u8]) -> Result<()> {
    ensure!(
        path.file_name()
            .is_some_and(|n| n.to_string_lossy().to_lowercase().ends_with(".bobbin.json")),
        "Use a filename ending in .bobbin.json."
    );
    let mut out = tempfile::NamedTempFile::new_in(
        path.parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new(".")),
    )?;
    out.write_all(data)?;
    out.as_file().sync_all()?;
    out.persist_noclobber(path)
        .context("Could not save the template. Choose a new filename in a writable folder")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    const FORGE: &[u8] = include_bytes!("../../docs/bobbin-kit/forge.bobbin.json");
    const MALLOW: &[u8] = include_bytes!("../../docs/bobbin-kit/mallow.bobbin.json");

    #[test]
    fn portable_export_keeps_visuals_and_strips_local_state() -> Result<()> {
        let (mut draft, _) =
            Preset::Orbit.start("private-model".into(), Some("private-project".into()))?;
        draft.project_id = Some("private-project-id".into());
        draft.requirements.insert(crate::requirements::Tool::Git);
        draft.checklist_id=id()?;
        draft.routes.insert(crate::sync::remote::delegation::Ability::Image,vec![crate::sync::remote::delegation::Endpoint{
            device:"private-executor".into(),grant:"private-approval".into()
        }]);
        draft.web = true;
        draft.output_files = true;
        draft.read_project = true;
        draft.check_back = true;
        draft.sigil.seed = u64::MAX - 2;
        draft.sigil.motion_seed = u64::MAX;
        draft.sigil.shell = sigil::Shell::Lantern;
        draft.sigil.motion = false;
        draft
            .sigil
            .models
            .insert("private-model".into(), Default::default());
        draft.sigil.lineage = Some(sigil::Lineage {
            parent: "private-parent".into(),
            depth: 2,
        });
        let (_, tasks, _) = parse(FORGE)?;
        for picture in [
            Picture::Companion,
            Picture::Initials,
            Picture::Spool,
            Picture::Shuttle,
            Picture::Loop,
            Picture::Sigil,
            Picture::Character,
        ] {
            draft.picture = picture;
            let bytes = export(&draft, &tasks)?;
            assert!(!String::from_utf8_lossy(&bytes).contains("private-"));
            let (other, imported, _) = parse(&bytes)?;
            assert_eq!(other.picture, picture);
            assert!(
                other.shows_sigil()
                    && other.sigil.models.is_empty()
                    && other.sigil.lineage.is_none()
            );
            assert_eq!(other.sigil.seed, draft.sigil.seed);
            assert_eq!(other.sigil.motion_seed, draft.sigil.motion_seed);
            assert_eq!(other.sigil.kernel, draft.sigil.kernel);
            assert!(!other.sigil.motion);
            if picture == Picture::Character {
                assert_eq!(other.sigil.shell, draft.sigil.shell);
            }
            assert!(other.model.is_empty() && other.project.is_none() && !other.continuity);
            assert_eq!(other.checklist_id,draft.checklist_id);
            assert_eq!(other.requirements,draft.requirements);
            assert!(other.routes.is_empty());
            assert!(!String::from_utf8_lossy(&bytes).contains("private-approval"));
            assert!(!other.web && !other.output_files && !other.read_project && !other.check_back);
            assert_eq!(imported[0].prompt, tasks[0].prompt);
        }
        draft.picture = Picture::Companion;
        draft.sigil_badge = false;
        let bare = export(&draft, &[])?;
        assert!(!parse(&bare)?.0.shows_sigil());
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("sample.bobbin.json");
        write_export(&path, &bare)?;
        assert!(write_export(&path, b"overwritten").is_err());
        assert_eq!(std::fs::read(&path)?, bare);
        assert!(import(&path)?.1.is_empty());
        Ok(())
    }

    #[test]
    #[ignore = "Use an isolated SPINDLE_DATA_DIR for the artwork cache"]
    fn embedded_sheet_and_custom_portrait_export() -> Result<()> {
        ensure!(
            std::env::var_os("SPINDLE_DATA_DIR").is_some(),
            "Use a test data directory"
        );
        let (mut draft, tasks) = Preset::Mallow.start("local".into(), None)?;
        let bytes = export(&draft, &tasks)?;
        let (other, _, image) = parse(&bytes)?;
        assert_eq!(other.picture, Picture::Sheet);
        let pixels = image.unwrap();
        assert_eq!(pixels, load_sheet(draft.avatar.as_deref().unwrap())?);
        draft.avatar = Some(store_png(
            &image::imageops::crop_imm(&pixels, 0, 0, 362, 362).to_image(),
        )?);
        draft.picture = Picture::Initials;
        let (_, _, image) = parse(&export(&draft, &[])?)?;
        assert_eq!(image.unwrap().dimensions(), (256, 256));
        Ok(())
    }

    #[test]
    fn sigils_are_per_bobbin_and_the_design_survives_hiding() -> Result<()> {
        let (plain, _, _) = parse(FORGE)?;
        assert!(!plain.shows_sigil());
        for (data, kernel) in [
            (
                include_bytes!("../../docs/bobbin-kit/orbit.bobbin.json").as_slice(),
                sigil::Kernel::Horizon,
            ),
            (
                include_bytes!("../../docs/bobbin-kit/bastion.bobbin.json").as_slice(),
                sigil::Kernel::Star,
            ),
        ] {
            let (mut draft, _, _) = parse(data)?;
            assert!(draft.shows_sigil() && !draft.standalone_sigil());
            assert_eq!(draft.sigil.mark("any model").kernel, kernel);
            draft.sigil_badge = false;
            let restored: Draft = serde_json::from_slice(&serde_json::to_vec(&draft)?)?;
            assert!(!restored.shows_sigil());
            assert_eq!(restored.sigil, draft.sigil);
        }
        let old: Draft = serde_json::from_value(json!({"picture":"Character"}))?;
        assert!(old.shows_sigil() && old.standalone_sigil());
        let simple: Draft = serde_json::from_value(json!({"picture":"Companion","form":"Orbit"}))?;
        assert!(!simple.shows_sigil());
        for invalid in [
            json!({"geometry":"diamond"}),
            json!({"color":6}),
            json!({"model":"override"}),
        ] {
            let mut pack: serde_json::Value = serde_json::from_slice(FORGE)?;
            pack["sigil"] = invalid;
            assert!(parse(pack.to_string().as_bytes()).is_err());
        }
        Ok(())
    }

    #[test]
    fn shipped_templates_are_portable_and_inert() -> Result<()> {
        let (draft, tasks, img) = parse(FORGE)?;
        assert_eq!(draft.form, Form::Forge);
        assert!(img.is_none() && draft.model.is_empty() && draft.project.is_none());
        assert!(
            !draft.web
                && !draft.output_files
                && !draft.check_back
                && !draft.read_project
                && !draft.continuity
        );
        assert_eq!(tasks.len(), 1);
        let (draft, tasks, img) = parse(MALLOW)?;
        assert_eq!(draft.picture, Picture::Sheet);
        assert_eq!(tasks[0].title, "Reading journal");
        let image = img.unwrap();
        assert_eq!(image.dimensions(), (2172, 724));
        assert_eq!(image.get_pixel(0, 0)[3], 0);
        Ok(())
    }

    #[test]
    fn rejects_unknown_capabilities_and_external_assets() {
        let valid: serde_json::Value = serde_json::from_slice(FORGE).unwrap();
        let rejected = |v: &serde_json::Value| assert!(parse(v.to_string().as_bytes()).is_err());
        for field in [
            "model",
            "project",
            "web",
            "check_back",
            "read_project",
            "nearby",
            "schedule",
            "credentials",
            "command",
        ] {
            let mut pack = valid.clone();
            pack[field] = json!(true);
            rejected(&pack);
        }
        for avatar in [
            json!({"kind":"sheet","png":"https://invalid.local/test.png"}),
            json!({"kind":"builtin","form":"Pip","path":"../a.png"}),
            json!({"kind":"builtin","form":"Missing"}),
            json!({"kind":"portrait","png":"AAAA"}),
        ] {
            let mut pack = valid.clone();
            pack["avatar"] = avatar;
            rejected(&pack);
        }
        for (key, value) in [
            ("version", json!(2)),
            ("name", json!("🧵".repeat(21))),
            ("purpose", json!("\n")),
            (
                "assignments",
                json!(vec![valid["assignments"][0].clone(); 9]),
            ),
        ] {
            let mut pack = valid.clone();
            pack[key] = value;
            rejected(&pack);
        }
        let mut pack = valid;
        pack["assignments"][0]["schedule"] = json!({"enabled":true});
        rejected(&pack);
    }

    #[test]
    fn checks_pose_dimensions_visibility_and_static_portraits() {
        let encode = |w, h, alpha| {
            let mut out = Cursor::new(Vec::new());
            let img = image::RgbaImage::from_pixel(w, h, image::Rgba([12, 21, 42, alpha]));
            img.write_to(&mut out, image::ImageFormat::Png).unwrap();
            out.into_inner()
        };
        assert!(decode_png(&encode(384, 64, 255), true).is_ok());
        assert!(decode_png(&encode(384, 128, 255), true).is_ok());
        assert!(decode_png(&encode(384, 128, 0), true).is_err());
        assert!(decode_png(&encode(384, 127, 255), true).is_err());
        assert!(decode_png(&encode(378, 63, 255), true).is_err());
        let pack = json!({"version":1,"name":"P","purpose":"Review","avatar":{"kind":"portrait","png":STANDARD.encode(encode(100,100,255))}});
        assert_eq!(
            parse(pack.to_string().as_bytes())
                .unwrap()
                .2
                .unwrap()
                .dimensions(),
            (256, 256)
        );
    }
}
