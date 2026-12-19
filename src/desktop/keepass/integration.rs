//! Opt-in test of the installed CLI and the actual desktop unlock worker.
//! There is deliberately no argument for an existing KDBX or remote server.
use super::*;
use crate::{
    automation::Observation,
    ollama::{Message, Ollama},
    state::Store,
};
use anyhow::{Context, ensure};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, Command, Stdio},
    time::Duration,
};

const ENTRY: &str = "Development/Example API";

fn provision(dir: &Path, pass: &str, key: &str) -> Result<String> {
    let db = dir.join("Spindle test only.kdbx");
    ensure!(!db.try_exists()?, "Expected a fresh fixture directory");
    let path = db.to_str().context("Invalid fixture path")?;
    let exe = crate::keepass::executable()?;
    for (args, lines) in [
        (
            vec!["db-create", "-q", "-p", "-t", "100", path],
            vec![pass, pass],
        ),
        (vec!["mkdir", "-q", path, "Development"], vec![pass]),
        (vec!["add", "-q", "-p", path, ENTRY], vec![pass, key]),
    ] {
        let mut child = Command::new(&exe)
            .current_dir(dir)
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let mut input = child.stdin.take().unwrap();
        for value in lines {
            writeln!(input, "{value}")?;
        }
        drop(input);
        ensure!(
            child.wait()?.success(),
            "KeePassXC fixture command failed at {}",
            args[0]
        );
    }
    ensure!(db.is_file(), "No temporary KDBX was created");
    Ok(path.to_owned())
}

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
impl Server {
    fn start(dir: &Path, key: &str) -> Result<(Self, String, reqwest::Client)> {
        let mut server = Self(
            Command::new(if cfg!(windows) {
                "python.exe"
            } else {
                "python3"
            })
            .args(["-I", "-c", include_str!("../../../tests/keepass_https.py")])
            .current_dir(dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?,
        );
        writeln!(server.0.stdin.as_mut().unwrap(), "{key}")?;
        let mut port = String::new();
        BufReader::new(server.0.stdout.take().unwrap()).read_line(&mut port)?;
        let port = port
            .trim()
            .parse::<u16>()
            .context("Failed to start the Python TLS fixture")?;
        let cert = reqwest::Certificate::from_pem(&fs::read(dir.join("fixture.pem"))?)?;
        let client = reqwest::Client::builder()
            .no_proxy()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .tls_built_in_root_certs(false)
            .add_root_certificate(cert)
            .timeout(Duration::from_secs(8))
            .build()?;
        Ok((server, format!("https://127.0.0.1:{port}/v1"), client))
    }
}

fn receive(form: &mut Form) -> Result<Option<Connection>> {
    ensure!(form.password.is_empty(), "Unlock password still in form");
    form.pending
        .take()
        .context("Unlock did not start")?
        .recv_timeout(Duration::from_secs(35))?
}

#[tokio::test]
#[ignore = "Uses the installed KeePassXC CLI and a local Python TLS server"]
async fn real_keepassxc_broker_roundtrip() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    let password = crate::sync::core::hex(&crate::vault::random::<24>()?);
    let key = crate::sync::core::hex(&crate::vault::random::<32>()?);
    let database = provision(dir, &password, &key)?;
    let before = fs::read(&database)?;
    let (server, base, client) = Server::start(dir, &key)?;
    let api = Ollama::with_client(client.clone());
    let catalog = format!("{base}/models");
    ensure!(
        client.get(&catalog).send().await?.status() == 401,
        "Test endpoint accepted no credential"
    );
    ensure!(
        client
            .get(&catalog)
            .bearer_auth("different")
            .send()
            .await?
            .status()
            == 401,
        "Test endpoint accepted a wrong credential"
    );

    let mut form = Form {
        database: database.clone(),
        entry: ENTRY.into(),
        enabled: true,
        ..Default::default()
    };
    for (entry, pass) in [
        (ENTRY, "incorrect"),
        ("Development/Absent", password.as_str()),
    ] {
        form.entry = entry.into();
        form.password = pass.into();
        form.connect(Connection {
            name: "Test".into(),
            base: base.clone(),
            protocol: Protocol::Responses,
            key: String::new(),
        });
        let Err(e) = receive(&mut form) else {
            anyhow::bail!("Unlock unexpectedly succeeded")
        };
        ensure!(
            !e.to_string().contains(&key) && !e.to_string().contains(pass),
            "Failure leaked test credentials"
        );
    }
    form.entry = ENTRY.into();
    for protocol in [
        Protocol::Responses,
        Protocol::Messages,
        Protocol::ChatCompletions,
    ] {
        form.password = password.clone();
        form.connect(Connection {
            name: "Test".into(),
            base: base.clone(),
            protocol,
            key: String::new(),
        });
        let ticket = receive(&mut form)?.context("Missing grant")?;
        let command = serde_json::to_string(&ticket)?;
        ensure!(
            !command.contains(&password) && !command.contains(&key) && !command.contains(ENTRY),
            "Unsafe provider command"
        );
        ensure!(
            crate::keepass::redeem(&ticket.key, &format!("{base}/elsewhere"), protocol).is_err(),
            "Grant accepted a different route"
        );
        let id = Provider::new_id()?;
        let provider = Provider::connect(
            serde_json::from_str(&command)?,
            id.clone(),
            id.clone(),
            &client,
        )
        .await?;
        ensure!(
            crate::keepass::redeem(&ticket.key, &base, protocol).is_err(),
            "Grant was reusable"
        );
        ensure!(
            provider.models == ["fixture-model"] && provider.key().is_err(),
            "Catalog or export protection failed"
        );
        let binding = Binding::parse(provider.keepass().context("Missing binding")?)?;
        let work = dir.join(id);
        {
            let (store, mut state) = Store::open_directory(&work)?;
            state.providers.push(provider);
            let raw = serde_json::to_string(&state)?;
            ensure!(
                !raw.contains(&password) && !raw.contains(&key),
                "Credential in serialized workspace"
            );
            store.save(&state)?;
        }
        binding.lock();
        let (_store, mut reloaded) = Store::open_directory(&work)?;
        let provider = reloaded
            .providers
            .pop()
            .context("Missing persisted provider")?;
        let saved = Binding::parse(provider.keepass().context("Binding not restored")?)?;
        ensure!(
            !saved.unlocked() && provider.access(&client).await.is_err(),
            "Locked connection still active"
        );
        form.password = password.clone();
        form.start(saved.clone(), None);
        ensure!(
            receive(&mut form)?.is_none() && saved.unlocked(),
            "Re-unlock failed"
        );
        let answer = provider
            .chat(
                &api,
                "fixture-model",
                &[Message::new("user", "hello")],
                100,
                &mut Observation::default(),
            )
            .await?;
        ensure!(answer == "verified", "Authenticated chat failed");
        provider.forget_key()?;
        ensure!(
            !saved.unlocked() && provider.access(&client).await.is_err(),
            "Disconnect left a usable grant"
        );
        println!(
            "{} passed catalog, save, reload, lock, re-unlock, HTTPS chat and disconnect",
            protocol.label()
        );
    }
    ensure!(
        fs::read(database)? == before,
        "The broker modified the fixture database"
    );
    drop(server);
    temp.close()?;
    Ok(())
}
