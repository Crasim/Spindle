//! Local KeePassXC credential broker. Only the desktop can mint a grant.
//! The password is used once through stdin. A short-lived API key stays in
//! this process. Only the binding is saved by the encrypted workspace.
use crate::providers::Protocol;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    sync::Mutex,
    time::{Duration, Instant},
};

pub const PREFIX: &str = "keepass://";
const LIFETIME: Duration = Duration::from_secs(30 * 60);

#[cfg(not(target_os = "android"))]
pub(crate) fn executable() -> Result<std::path::PathBuf> {
    #[cfg(windows)]
    let exe = std::path::PathBuf::from(
        std::env::var_os("ProgramFiles").context("Missing Program Files")?,
    )
    .join("KeePassXC")
    .join("keepassxc-cli.exe");
    #[cfg(not(windows))]
    let exe = std::path::PathBuf::from("/usr/bin/keepassxc-cli");
    ensure!(
        exe.is_absolute() && exe.is_file(),
        "Install KeePassXC with keepassxc-cli in its standard location"
    );
    Ok(exe)
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Binding {
    pub database: String,
    pub entry: String,
    pub base: String,
    pub protocol: Protocol,
    id: String,
}

struct Lease {
    binding: Binding,
    key: String,
    expires: Instant,
    pending: bool,
}
static LEASES: Mutex<BTreeMap<String, Lease>> = Mutex::new(BTreeMap::new());

impl Binding {
    fn validate(&self, base: &str, protocol: Protocol) -> Result<()> {
        ensure!(
            self.base == base
                && self.protocol == protocol
                && matches!(
                    protocol,
                    Protocol::Messages | Protocol::ChatCompletions | Protocol::Responses
                ),
            "This KeePass grant belongs to a different provider"
        );
        ensure!(
            crate::local_servers::address(base)? == base && base.starts_with("https://"),
            "Use an HTTPS endpoint for a KeePass connection"
        );
        Ok(())
    }
    #[cfg(not(target_os = "android"))]
    pub fn new(database: &str, entry: &str, base: &str, protocol: Protocol) -> Result<Self> {
        let path = std::path::Path::new(database.trim());
        ensure!(
            path.is_absolute()
                && path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("kdbx")),
            "Choose a .kdbx file"
        );
        ensure!(
            !entry.trim().is_empty()
                && !entry.starts_with('-')
                && !entry.chars().any(char::is_control),
            "Enter a KeePass group and entry"
        );
        let binding = Self {
            database: database.trim().to_owned(),
            entry: entry.to_owned(),
            base: crate::local_servers::address(base)?,
            protocol,
            id: crate::providers::Provider::new_id()?,
        };
        binding.validate(&binding.base, protocol)?;
        Ok(binding)
    }
    pub fn parse(value: &str) -> Result<Self> {
        serde_json::from_str(
            value
                .strip_prefix(PREFIX)
                .context("Invalid KeePass reference")?,
        )
        .context("Invalid KeePass reference")
    }
    #[cfg(not(target_os = "android"))]
    pub fn unlocked(&self) -> bool {
        LEASES
            .lock()
            .unwrap()
            .get(&self.id)
            .is_some_and(|l| l.expires > Instant::now())
    }
    pub fn lock(&self) {
        LEASES.lock().unwrap().remove(&self.id);
    }
    #[cfg(not(target_os = "android"))]
    fn grant(&self, key: String, new: bool) -> Result<String> {
        let expires = Instant::now() + LIFETIME;
        let id = self.id.clone();
        LEASES.lock().unwrap().insert(
            id.clone(),
            Lease {
                binding: self.clone(),
                key,
                expires,
                pending: new,
            },
        );
        // Drop the key on expiry even if the user leaves the app idle.
        std::thread::spawn(move || {
            std::thread::sleep(LIFETIME);
            let mut leases = LEASES.lock().unwrap();
            if leases.get(&id).is_some_and(|l| l.expires == expires) {
                leases.remove(&id);
            }
        });
        Ok(format!("{PREFIX}{}", self.id))
    }
    #[cfg(not(target_os = "android"))]
    pub fn unlock(&self, password: String, new: bool) -> Result<String> {
        self.validate(&self.base, self.protocol)?;
        ensure!(
            !password.is_empty() && !password.contains(['\r', '\n', '\0']),
            "Enter a single-line database password"
        );
        let exe = executable()?;
        let mut cmd = tokio::process::Command::new(&exe);
        cmd.current_dir(exe.parent().unwrap()).env_clear();
        for name in [
            "SystemRoot",
            "WINDIR",
            "LANG",
            "LC_ALL",
            "HOME",
            "USERPROFILE",
            "APPDATA",
            "LOCALAPPDATA",
            "TEMP",
            "TMP",
        ] {
            if let Some(value) = std::env::var_os(name) {
                cmd.env(name, value);
            }
        }
        #[cfg(windows)]
        cmd.creation_flags(0x08000000);
        cmd.args([
            "show",
            "-q",
            "-s",
            "-a",
            "Password",
            "--",
            &self.database,
            &self.entry,
        ]);
        let key = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(read_entry(cmd, password))?;
        self.grant(key, new)
    }
}

#[cfg(not(target_os = "android"))]
async fn read_entry(mut cmd: tokio::process::Command, password: String) -> Result<String> {
    use std::process::Stdio;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    tokio::time::timeout(Duration::from_secs(25), async move {
        let mut child = cmd
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("Could not start KeePassXC CLI")?;
        let mut input = child.stdin.take().context("KeePass input unavailable")?;
        input.write_all(password.as_bytes()).await?;
        drop(password);
        input.write_all(b"\n").await?;
        drop(input);
        let mut out = Vec::new();
        child
            .stdout
            .take()
            .context("KeePass output unavailable")?
            .take(4099)
            .read_to_end(&mut out)
            .await?;
        ensure!(
            out.len() < 4099 && child.wait().await?.success(),
            "Could not unlock this KeePass entry. Check the database, password and entry path."
        );
        let key = out.strip_suffix(b"\n").unwrap_or(&out);
        let key = key.strip_suffix(b"\r").unwrap_or(key);
        ensure!(
            !key.is_empty() && key.len() <= 4096 && key.iter().all(u8::is_ascii_graphic),
            "The selected Password field must contain one API key"
        );
        Ok(String::from_utf8(key.to_vec()).unwrap())
    })
    .await
    .context("KeePassXC timed out")?
}

pub fn redeem(ticket: &str, base: &str, protocol: Protocol) -> Result<(String, String)> {
    let id = ticket.strip_prefix(PREFIX).context("Invalid grant")?;
    let mut leases = LEASES.lock().unwrap();
    let lease = leases
        .get_mut(id)
        .context("Unlock KeePass on this device")?;
    lease.binding.validate(base, protocol)?;
    ensure!(
        lease.pending && lease.expires > Instant::now(),
        "Unlock KeePass again"
    );
    lease.pending = false;
    Ok((
        format!("{PREFIX}{}", serde_json::to_string(&lease.binding)?),
        lease.key.clone(),
    ))
}

pub fn access(reference: &str, base: &str, protocol: Protocol) -> Result<String> {
    let binding = Binding::parse(reference)?;
    binding.validate(base, protocol)?;
    let leases = LEASES.lock().unwrap();
    let lease = leases
        .get(&binding.id)
        .context("Unlock KeePass in Settings › Model providers on this device")?;
    lease.binding.validate(base, protocol)?;
    ensure!(
        lease.expires > Instant::now()
            && !lease.pending
            && binding.entry == lease.binding.entry
            && binding.database == lease.binding.database,
        "Unlock this KeePass entry again"
    );
    Ok(lease.key.clone())
}

#[cfg(all(test, not(target_os = "android")))]
mod tests {
    use super::*;
    #[tokio::test]
    async fn isolated_helper_receives_stdin_and_rejects_failed_or_multiline_output() -> Result<()> {
        // The fixture accepts no password argument or environment variable.
        let program = if cfg!(windows) {
            "python.exe"
        } else {
            "python3"
        };
        for (body, valid) in [
            ("print('fake-key')", true),
            ("print('line1');print('line2')", false),
            ("print('fake-key');sys.exit(1)", false),
        ] {
            let mut cmd = tokio::process::Command::new(program);
            let script = format!(
                "import sys\nassert len(sys.argv)==1 and sys.stdin.readline().strip()=='test-pass'\n{body}"
            );
            cmd.args(["-I", "-S", "-c", &script]);
            let result = read_entry(cmd, "test-pass".into()).await;
            if valid {
                assert_eq!(result?, "fake-key");
            } else {
                let error = result.unwrap_err().to_string();
                assert!(!error.contains("fake-key") && !error.contains("line1"));
            }
        }
        Ok(())
    }
    #[test]
    fn broker_requires_local_grant_and_pins_the_endpoint() -> Result<()> {
        let path = std::env::temp_dir().join("nonexistent.kdbx");
        let p = Protocol::Responses;
        let host = "https://example.invalid/v1";
        let b = Binding::new(&path.to_string_lossy(), "Dev/API", host, p)?;
        assert!(Binding::new(&b.database, "Dev/API", "http://example.invalid", p).is_err());
        assert!(Binding::new(&b.database, "Dev/API", host, Protocol::ChatGpt).is_err());
        let ticket = b.grant("fixture-secret".into(), true)?;
        assert!(!ticket.contains("fixture-secret") && !ticket.contains("Dev/API"));
        assert!(redeem(&ticket, "https://other.invalid", p).is_err());
        let (reference, key) = redeem(&ticket, host, p)?;
        assert_eq!(key, "fixture-secret");
        assert!(!reference.contains(&key));
        assert!(redeem(&ticket, host, p).is_err());
        assert!(access(&reference, host, Protocol::Messages).is_err());
        assert!(access(&reference, "https://other.invalid", p).is_err());
        assert_eq!(access(&reference, host, p)?, key);
        let mut provider: crate::providers::Provider = serde_json::from_value(serde_json::json!({
            "id":"p-test","name":"dev","protocol":"Responses","base":host,"credential":reference,
            "models":[],"needs_auth":true
        }))?;
        assert!(provider.key().is_err());
        assert!(provider.store_key("other").is_err());
        assert!(!serde_json::to_string(&provider)?.contains(&key));
        b.lock();
        assert!(access(&reference, host, p).is_err());
        Ok(())
    }
}
