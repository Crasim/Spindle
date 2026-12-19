//! Setup destinations are app-owned. A chat, model or imported project cannot
//! supply a download URL or command. Detection only checks for files on demand.
use crate::engine::cli_helpers::Cli;
use eframe::egui;
use std::sync::mpsc;

struct Guide {
    name: &'static str,
    purpose: &'static str,
    url: &'static str,
    detect: Option<fn() -> bool>,
}

const KEEPASS: Guide = Guide {
    name: "KeePassXC",
    purpose: "Read one provider key via keepassxc-cli. Install to the standard location. The desktop app can stay closed and startup can stay off.",
    url: "https://keepassxc.org/download/",
    detect: Some(|| crate::keepass::executable().is_ok()),
};
pub(super) const RUST: &str = "https://rustup.rs/";
const GUIDES: &[Guide] = &[
    KEEPASS,
    Guide {
        name: "Rust stable",
        purpose: "Compile Rust projects. Install the stable host toolchain, then check Sandbox.",
        url: RUST,
        detect: Some(crate::rust_build::available),
    },
    Guide {
        name: "Git",
        purpose: "Review project changes and create commits. Make git available on PATH.",
        url: "https://git-scm.com/downloads/",
        detect: Some(|| {
            std::env::var_os("PATH").is_some_and(|paths| {
                std::env::split_paths(&paths).any(|p| {
                    p.is_absolute()
                        && p.join(if cfg!(windows) { "git.exe" } else { "git" })
                            .is_file()
                })
            })
        }),
    },
    Guide {
        name: "Ollama",
        purpose: "Serve chat models locally or connect to an existing server under Chat models.",
        url: "https://ollama.com/download",
        detect: None,
    },
    Guide {
        name: "LM Studio",
        purpose: "Start an OpenAI-compatible local server and add its address under Chat models.",
        url: "https://lmstudio.ai/download",
        detect: None,
    },
    Guide {
        name: "ComfyUI",
        purpose: "Run image workflows on this device or another computer. Add the server under Image.",
        url: "https://www.comfy.org/download",
        detect: None,
    },
];

pub(super) fn keepass_help(ui: &mut egui::Ui) {
    ui.hyperlink_to("Get KeePassXC with its CLI", KEEPASS.url);
    ui.weak(KEEPASS.purpose);
}

pub(super) fn python_setup(ui: &mut egui::Ui, busy: bool) -> Option<String> {
    ui.weak("Project previews use Python. Spindle transfers open without it.");
    if cfg!(all(
        target_arch = "x86_64",
        any(windows, target_os = "linux")
    )) {
        ui.weak("Spindle downloads its own Python from GitHub and checks the pinned SHA-256. Check progress in Settings › Sandbox.");
        if ui
            .add_enabled(
                !busy,
                egui::Button::new(format!("Set up Python {}", crate::runtime::PIN.version)),
            )
            .clicked()
        {
            return Some("/runtime-install".into());
        }
    } else {
        ui.weak("Use a Spindle transfer or install your system’s Python 3 at /usr/bin/python3.");
        ui.hyperlink_to("Python downloads", "https://www.python.org/downloads/");
    }
    None
}

struct Checks {
    python: bool,
    guides: Vec<Option<bool>>,
    helpers: Vec<bool>,
}

#[derive(Default)]
pub(super) struct Setup {
    checks: Option<Checks>,
    pending: Option<mpsc::Receiver<Checks>>,
}

fn status(ui: &mut egui::Ui, found: Option<bool>) {
    if let Some(found) = found {
        ui.weak(if found { "Detected" } else { "Not detected" });
    }
}

impl Setup {
    fn check(&mut self, ui: &mut egui::Ui) {
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(result) => {
                    self.checks = Some(result);
                    self.pending = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.pending = None,
                Err(mpsc::TryRecvError::Empty) => {
                    ui.spinner();
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(100));
                }
            }
        }
        if ui
            .add_enabled(
                self.pending.is_none(),
                egui::Button::new("Check this computer"),
            )
            .clicked()
        {
            let (tx, rx) = mpsc::channel();
            self.pending = Some(rx);
            self.checks = None;
            std::thread::spawn(move || {
                let _ = tx.send(Checks {
                    python: crate::migration::interpreter().is_some(),
                    guides: GUIDES
                        .iter()
                        .map(|g| g.detect.map(|check| check()))
                        .collect(),
                    helpers: Cli::ALL.iter().map(|cli| cli.find().is_ok()).collect(),
                });
            });
            ui.ctx().request_repaint();
        }
    }

    pub(super) fn checklist(
        &mut self,
        ui: &mut egui::Ui,
        tools: &mut crate::requirements::List,
        busy: bool,
    ) -> Option<String> {
        use crate::requirements::Tool::*;
        let mut command = None;
        egui::CollapsingHeader::new(format!("Setup checklist · {} required",tools.len())).id_salt("spindle-required-tools").show(ui,|ui|{
            ui.weak("Choose what this work needs. Only the list travels. Check this computer again after installation. Connections and permissions are configured separately.");
            self.check(ui);
            let checks=self.checks.as_ref();
            let mut item=|id,name:&str,url:&str,purpose:&str,found:Option<bool>,server:bool|{
                let mut required=tools.contains(&id);
                ui.horizontal_wrapped(|ui|{
                    if ui.checkbox(&mut required,name).changed(){
                        if required {tools.insert(id);} else {tools.remove(&id);}
                    }
                    if required {
                        if server {ui.weak("Review connection");}
                        else if found.is_none(){ui.weak("Unchecked");}
                        else {status(ui,found);}
                        ui.hyperlink_to("Setup ↗",url);
                    }
                });
                if required {ui.weak(purpose);}
            };
            item(Python,"Python","https://www.python.org/downloads/","Project imports. Spindle transfers also work without Python.",checks.map(|c|c.python),false);
            for (i,(id,g)) in [KeePass,Rust,Git,Ollama,LmStudio,ComfyUi].into_iter().zip(GUIDES).enumerate(){
                item(id,g.name,g.url,g.purpose,checks.and_then(|c|c.guides[i]),g.detect.is_none());
            }
            for (i,(id,cli)) in [Codex,Claude].into_iter().zip(Cli::ALL).enumerate(){
                item(id,cli.label(),cli.docs(),"Optional coding helper. Sign in and review the billing account on this device.",checks.map(|c|c.helpers[i]),false);
            }
            if tools.contains(&Python) && checks.is_some_and(|c|!c.python){command=python_setup(ui,busy);}
        });
        if command.is_some() {
            self.checks = None;
        }
        command
    }
    pub(super) fn show(&mut self, ui: &mut egui::Ui, busy: bool) -> Option<String> {
        let command = ui.collapsing("Optional tools and downloads", |ui| {
            ui.weak("Only set up the tools you use. Check this computer for local programs after installing them. This does not test accounts, open databases or contact servers.");
            self.check(ui);
            let checks = self.checks.as_ref();
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                ui.strong("Python for project imports");
                status(ui, checks.map(|c| c.python));
            });
            let install = checks.is_some_and(|c| !c.python).then(|| python_setup(ui, busy)).flatten();
            ui.weak("Set up Spindle’s Python and the C/C++ compiler in Settings › Sandbox. Voice model downloads are under Model providers › Voice.");
            for (i,g) in GUIDES.iter().enumerate() {
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    ui.hyperlink_to(g.name, g.url);
                    status(ui, checks.and_then(|c| c.guides[i]));
                });
                ui.weak(g.purpose);
            }
            for (i,cli) in Cli::ALL.iter().enumerate() {
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    ui.hyperlink_to(cli.label(), cli.docs());
                    status(ui, checks.map(|c| c.helpers[i]));
                });
                ui.weak(format!("Optional coding helper. Sign in with {}. Check which account pays for usage before enabling it.", cli.login()));
            }
            install
        }).body_returned.flatten();
        if command.is_some() {
            self.checks = None;
        }
        command
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn external_setup_destinations_are_fixed_https_links() {
        let mut names = std::collections::BTreeSet::new();
        for (name, url) in GUIDES
            .iter()
            .map(|g| (g.name, g.url))
            .chain(Cli::ALL.map(|cli| (cli.label(), cli.docs())))
        {
            assert!(names.insert(name));
            let url = reqwest::Url::parse(url).unwrap();
            assert_eq!(url.scheme(), "https");
            assert!(url.has_host() && url.username().is_empty() && url.password().is_none());
        }
    }

    #[test]
    fn opening_setup_never_installs_or_probes() {
        let ctx = egui::Context::default();
        let mut setup = Setup::default();
        let out = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                assert!(setup.show(ui, false).is_none());
                assert!(python_setup(ui, false).is_none());
                keepass_help(ui);
            });
        });
        assert!(out.platform_output.commands.is_empty());
        assert!(setup.checks.is_none() && setup.pending.is_none());
    }
}
