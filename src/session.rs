//! Credentials are keyed by API origin and stored outside command inputs and output.
use crate::{Result, client::workspace_id};
use serde_json::json;
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
};

const MAX_RECORD: u64 = 2560;
const SERVICE: &str = "ai.spritesmith.cli";

pub struct Session {
    pub token: String,
    pub workspace: Option<String>,
}

pub fn valid_token(value: &str) -> bool {
    value.starts_with("sscli_")
        && (7..=512).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

impl Session {
    fn decode(data: &[u8]) -> Result<Self> {
        let value: serde_json::Value = serde_json::from_slice(data)
            .map_err(|_| "the saved sign-in is invalid. Run `spritesmith login` again")?;
        let token = value["token"]
            .as_str()
            .filter(|s| valid_token(s))
            .ok_or("the saved sign-in is invalid. Run `spritesmith login` again")?;
        let workspace = value["workspace"].as_str().filter(|s| workspace_id(s));
        Ok(Self {
            token: token.into(),
            workspace: workspace.map(str::to_owned),
        })
    }

    fn encode(&self) -> Vec<u8> {
        json!({"token": self.token, "workspace": self.workspace})
            .to_string()
            .into_bytes()
    }
}

pub struct Store {
    dir: PathBuf,
    key: String,
}

impl Store {
    pub fn new(origin: &str) -> Result<Self> {
        let dir = config_dir().ok_or("could not locate the spritesmith configuration directory")?;
        let dir = std::path::absolute(dir)?;
        let mut key = aws_lc_rs::digest::Context::new(&aws_lc_rs::digest::SHA256);
        key.update(origin.as_bytes());
        key.update(&[0]);
        key.update(dir.as_os_str().as_encoded_bytes());
        let key = key
            .finish()
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        Ok(Self {
            dir: dir.join("sessions"),
            key,
        })
    }

    fn path(&self) -> PathBuf {
        self.dir.join(format!("session-{}.json", self.key))
    }

    fn native_marker(&self) -> PathBuf {
        self.dir.join(format!("session-{}.native", self.key))
    }

    fn native_selected(&self) -> Result<bool> {
        Ok(cfg!(windows) || file::read(&self.native_marker())?.is_some())
    }

    pub fn load(&self) -> Result<Option<Session>> {
        if let Some(data) = file::read(&self.path())? {
            return Session::decode(&data).map(Some);
        }
        if !self.native_selected()? {
            return Ok(None);
        }
        match system::read(&self.key) {
            Ok(Some(data)) => Session::decode(&data).map(Some),
            Ok(None) => Ok(None),
            Err(()) => {
                Err("could not access the OS credential store to read the saved sign-in".into())
            }
        }
    }

    fn lock(&self) -> Result<File> {
        let file = file::lock(&self.dir, &self.key)?;
        file.lock()?;
        Ok(file)
    }

    pub fn save_login(&self, session: &Session) -> Result<()> {
        let _lock = self.lock()?;
        if self.load()?.is_some() {
            return Err(
                "a session is already saved for this API. Run `spritesmith logout` first".into(),
            );
        }
        let data = session.encode();
        if self.native_selected()? {
            return system::write(&self.key, &data)
                .map_err(|()| "could not save the sign-in in the OS credential store".into());
        }
        if system::write(&self.key, &data).is_ok() {
            if let Err(error) = file::write(&self.native_marker(), b"native") {
                let _ = system::remove(&self.key);
                return Err(error);
            }
            return Ok(());
        }
        file::write(&self.path(), &data)?;
        eprintln!(
            "warning: the OS credential store is unavailable. Sign-in was saved in a private configuration file"
        );
        Ok(())
    }

    pub fn set_workspace(&self, token: &str, workspace: Option<String>) -> Result<()> {
        let _lock = self.lock()?;
        let path = self.path();
        if let Some(data) = file::read(&path)? {
            let mut session = Session::decode(&data)?;
            check_current(&session, token)?;
            session.workspace = workspace;
            return file::write(&path, &session.encode());
        }
        let data = system::read(&self.key)
            .ok()
            .flatten()
            .ok_or("the saved sign-in changed or could not be accessed")?;
        let mut session = Session::decode(&data)?;
        check_current(&session, token)?;
        session.workspace = workspace;
        system::write(&self.key, &session.encode())
            .map_err(|()| "could not update the saved sign-in in the OS credential store".into())
    }

    pub fn remove(&self, token: &str) -> Result<bool> {
        let _lock = self.lock()?;
        let path = self.path();
        if let Some(data) = file::read(&path)? {
            if Session::decode(&data)?.token != token {
                return Ok(false);
            }
            file::remove(&path)?;
            return Ok(true);
        }
        match system::read(&self.key) {
            Ok(Some(data)) if Session::decode(&data)?.token == token => {
                system::remove(&self.key).map_err(
                    |()| "could not remove the saved sign-in from the OS credential store",
                )?;
                Ok(true)
            }
            Ok(_) => Ok(false),
            Err(()) => {
                Err("could not access the OS credential store to remove the saved sign-in".into())
            }
        }
    }
}

fn check_current(session: &Session, token: &str) -> Result<()> {
    if session.token == token {
        Ok(())
    } else {
        Err("the saved sign-in changed. Run the workspace command again".into())
    }
}

fn config_dir() -> Option<PathBuf> {
    let env = |name| {
        std::env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if let Some(dir) = env("SPRITESMITH_CONFIG_DIR") {
        return Some(dir);
    }
    let root = if cfg!(windows) {
        env("APPDATA")
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|p| p.join("Library/Application Support"))
    } else {
        env("XDG_CONFIG_HOME").or_else(|| env("HOME").map(|p| p.join(".config")))
    };
    root.map(|p| p.join("spritesmith"))
}

#[cfg(unix)]
mod file {
    use super::*;
    use std::{
        fs::{DirBuilder, OpenOptions},
        io::{ErrorKind, Read, Write},
        os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    };

    fn private(info: &fs::Metadata, dir: bool) -> Result<()> {
        let expected_type = if dir { info.is_dir() } else { info.is_file() };
        // SAFETY: geteuid has no pointer arguments and reports the process's effective owner.
        let owner = unsafe { libc::geteuid() };
        if !expected_type || info.uid() != owner || info.mode() & 0o077 != 0 {
            return Err("spritesmith sign-in storage requires an owner-only directory (0700) and regular files (0600)".into());
        }
        Ok(())
    }

    fn directory(dir: &Path, create: bool) -> Result<bool> {
        if create {
            DirBuilder::new().mode(0o700).recursive(true).create(dir)?;
        }
        match fs::symlink_metadata(dir) {
            Ok(info) => {
                private(&info, true)?;
                Ok(true)
            }
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    pub fn lock(dir: &Path, key: &str) -> Result<File> {
        directory(dir, true)?;
        let path = dir.join(format!("session-{key}.lock"));
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        private(&file.metadata()?, false)?;
        Ok(file)
    }

    pub fn read(path: &Path) -> Result<Option<Vec<u8>>> {
        let dir = path.parent().ok_or("invalid sign-in storage path")?;
        // Existing configurations from old CLI versions may have a public directory.
        // Inspect permissions only when a saved session is actually present.
        if matches!(fs::symlink_metadata(path), Err(e) if e.kind() == ErrorKind::NotFound) {
            return Ok(None);
        }
        if !directory(dir, false)? {
            return Ok(None);
        }
        let file = match OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
        {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        private(&file.metadata()?, false)?;
        let mut data = Vec::new();
        file.take(MAX_RECORD + 1).read_to_end(&mut data)?;
        if data.len() as u64 > MAX_RECORD {
            return Err("the saved sign-in is too large".into());
        }
        Ok(Some(data))
    }

    pub fn write(path: &Path, data: &[u8]) -> Result<()> {
        let dir = path.parent().ok_or("invalid sign-in storage path")?;
        directory(dir, true)?;
        let temporary = dir.join(format!(".session-{}.tmp", uuid::Uuid::new_v4()));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temporary)?;
        let result = (|| {
            file.write_all(data)?;
            file.sync_all()?;
            fs::rename(&temporary, path)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result
    }

    pub fn remove(path: &Path) -> Result<()> {
        fs::remove_file(path)?;
        Ok(())
    }
}

#[cfg(not(unix))]
mod file {
    use super::*;

    pub fn lock(dir: &Path, key: &str) -> Result<File> {
        fs::create_dir_all(dir)?;
        Ok(fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join(format!("session-{key}.lock")))?)
    }
    pub fn read(_path: &Path) -> Result<Option<Vec<u8>>> {
        Ok(None)
    }
    pub fn write(_path: &Path, _data: &[u8]) -> Result<()> {
        Err("could not save the sign-in in the OS credential store".into())
    }
    pub fn remove(_path: &Path) -> Result<()> {
        Ok(())
    }
}

#[cfg(target_os = "macos")]
mod system {
    use super::SERVICE;
    use security_framework::passwords::{
        delete_generic_password, get_generic_password, set_generic_password,
    };

    const ITEM_NOT_FOUND: i32 = -25300;

    pub fn read(key: &str) -> Result<Option<Vec<u8>>, ()> {
        match get_generic_password(SERVICE, key) {
            Ok(value) => Ok(Some(value)),
            Err(error) if error.code() == ITEM_NOT_FOUND => Ok(None),
            Err(_) => Err(()),
        }
    }
    pub fn write(key: &str, value: &[u8]) -> Result<(), ()> {
        set_generic_password(SERVICE, key, value).map_err(|_| ())
    }
    pub fn remove(key: &str) -> Result<(), ()> {
        match delete_generic_password(SERVICE, key) {
            Ok(()) => Ok(()),
            Err(error) if error.code() == ITEM_NOT_FOUND => Ok(()),
            Err(_) => Err(()),
        }
    }
}

#[cfg(target_os = "linux")]
mod system {
    use super::{MAX_RECORD, SERVICE};
    use std::{
        io::{Read, Write},
        process::{Command, ExitStatus, Stdio},
        thread,
        time::{Duration, Instant},
    };

    fn run(
        action: &str,
        key: &str,
        input: Option<&[u8]>,
    ) -> Result<(ExitStatus, Vec<u8>, bool), ()> {
        let mut command = Command::new("secret-tool");
        command.arg(action);
        if input.is_some() {
            command.arg("--label=Spritesmith CLI sign-in");
        }
        let mut child = command
            .args(["service", SERVICE, "account", key])
            .stdin(if input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| ())?;
        if let Some(input) = input
            && child.stdin.take().ok_or(())?.write_all(input).is_err()
        {
            let _ = child.kill();
            let _ = child.wait();
            return Err(());
        }
        let until = Instant::now() + Duration::from_secs(4);
        loop {
            if let Ok(Some(status)) = child.try_wait() {
                let mut output = Vec::new();
                child
                    .stdout
                    .take()
                    .ok_or(())?
                    .take(MAX_RECORD + 1)
                    .read_to_end(&mut output)
                    .map_err(|_| ())?;
                let error = child
                    .stderr
                    .take()
                    .ok_or(())?
                    .read(&mut [0])
                    .map_err(|_| ())?
                    != 0;
                return if output.len() as u64 <= MAX_RECORD {
                    Ok((status, output, error))
                } else {
                    Err(())
                };
            }
            if Instant::now() >= until {
                let _ = child.kill();
                let _ = child.wait();
                return Err(());
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn read(key: &str) -> Result<Option<Vec<u8>>, ()> {
        let (status, value, error) = run("lookup", key, None)?;
        if status.success() && !value.is_empty() {
            Ok(Some(value))
        } else if status.code() == Some(1) && value.is_empty() && !error {
            Ok(None)
        } else {
            Err(())
        }
    }
    pub fn write(key: &str, value: &[u8]) -> Result<(), ()> {
        run("store", key, Some(value))?
            .0
            .success()
            .then_some(())
            .ok_or(())
    }
    pub fn remove(key: &str) -> Result<(), ()> {
        let (status, _, _) = run("clear", key, None)?;
        status.success().then_some(()).ok_or(())
    }
}

#[cfg(windows)]
mod system {
    use super::{MAX_RECORD, SERVICE};
    use std::{io, ptr};
    use windows_sys::Win32::{
        Foundation::ERROR_NOT_FOUND,
        Security::Credentials::{
            CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree,
            CredReadW, CredWriteW,
        },
    };

    fn name(key: &str) -> Vec<u16> {
        format!("{SERVICE}:{key}")
            .encode_utf16()
            .chain([0])
            .collect()
    }

    fn not_found() -> bool {
        io::Error::last_os_error().raw_os_error() == Some(ERROR_NOT_FOUND as i32)
    }

    pub fn read(key: &str) -> Result<Option<Vec<u8>>, ()> {
        let target = name(key);
        let mut credential: *mut CREDENTIALW = ptr::null_mut();
        // SAFETY: target is NUL-terminated and the output pointer is writable.
        if unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut credential) } == 0 {
            return if not_found() { Ok(None) } else { Err(()) };
        }
        // SAFETY: a successful CredReadW returns a credential and its blob with this lifetime.
        unsafe {
            let result = if (*credential).CredentialBlobSize as u64 > MAX_RECORD
                || (*credential).CredentialBlob.is_null()
            {
                Err(())
            } else {
                let bytes = std::slice::from_raw_parts(
                    (*credential).CredentialBlob,
                    (*credential).CredentialBlobSize as usize,
                );
                Ok(Some(bytes.to_vec()))
            };
            CredFree(credential.cast());
            result
        }
    }
    pub fn write(key: &str, value: &[u8]) -> Result<(), ()> {
        let mut target = name(key);
        let mut value = value.to_vec();
        let credential = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: target.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            CredentialBlobSize: value.len() as u32,
            CredentialBlob: value.as_mut_ptr(),
            ..Default::default()
        };
        // SAFETY: the target and blob each live through the call.
        (unsafe { CredWriteW(&credential, 0) } != 0)
            .then_some(())
            .ok_or(())
    }
    pub fn remove(key: &str) -> Result<(), ()> {
        let target = name(key);
        // SAFETY: target is NUL-terminated and lives through the call.
        if unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) } != 0 || not_found() {
            Ok(())
        } else {
            Err(())
        }
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
mod system {
    pub fn read(_key: &str) -> Result<Option<Vec<u8>>, ()> {
        Err(())
    }
    pub fn write(_key: &str, _value: &[u8]) -> Result<(), ()> {
        Err(())
    }
    pub fn remove(_key: &str) -> Result<(), ()> {
        Err(())
    }
}
