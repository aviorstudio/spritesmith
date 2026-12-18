//! Result envelope, local input reading and never-clobber output files.
use crate::Result;
use serde_json::{Value, json};
use std::{
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    path::Path,
};

/// Bad command syntax: exit status 2.
#[derive(Debug)]
pub struct Usage(pub String);
impl std::fmt::Display for Usage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Usage {}
pub fn usage<T>(message: impl Into<String>) -> Result<T> {
    Err(Box::new(Usage(message.into())))
}

pub fn success(result: &Value) -> Value {
    json!({"v":1,"ok":true,"result":result})
}
pub fn failure(code: &str, message: &str, status: Option<u16>) -> Value {
    let mut error = json!({"code":code,"message":message});
    if let Some(status) = status {
        error["status"] = json!(status);
    }
    json!({"v":1,"ok":false,"error":error})
}

const INPUT_LIMIT: u64 = 100 << 20;

/// A file path, or `-` for stdin.
pub fn read_input(source: &str) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    if source == "-" {
        io::stdin().take(INPUT_LIMIT + 1).read_to_end(&mut data)?;
    } else {
        fs::File::open(source)
            .map_err(|e| format!("cannot read {source}: {e}"))?
            .take(INPUT_LIMIT + 1)
            .read_to_end(&mut data)
            .map_err(|e| format!("cannot read {source}: {e}"))?;
    }
    if data.len() as u64 > INPUT_LIMIT {
        return Err(format!("{source} is larger than 100 MiB").into());
    }
    Ok(data)
}

pub fn read_json(source: &str) -> Result<Value> {
    let name = if source == "-" { "stdin" } else { source };
    serde_json::from_slice(&read_input(source)?)
        .map_err(|e| format!("{name} is not valid JSON: {e}").into())
}

/// Inline JSON (starts with `[` or `{`) or a path/`-` holding JSON.
pub fn json_arg(value: &str) -> Result<Value> {
    if value.trim_start().starts_with(['[', '{']) {
        serde_json::from_str(value).map_err(|e| format!("invalid JSON argument: {e}").into())
    } else {
        read_json(value)
    }
}

pub fn read_text(source: &str) -> Result<String> {
    String::from_utf8(read_input(source)?).map_err(|_| format!("{source} is not UTF-8 text").into())
}

/// Fails before any request when the output path cannot be written.
pub fn check_target(path: &Path, force: bool) -> Result<()> {
    if path
        .as_os_str()
        .to_string_lossy()
        .ends_with(['/', std::path::MAIN_SEPARATOR])
    {
        return Err(format!(
            "{} names a directory; give a file path instead",
            path.display()
        )
        .into());
    }
    match fs::symlink_metadata(path) {
        Ok(info) if info.is_dir() => Err(format!(
            "{} is a directory; give a file path instead",
            path.display()
        )
        .into()),
        Ok(_) if force => Ok(()),
        Ok(_) => Err(format!(
            "{} already exists; spritesmith will not overwrite it (use --force to replace it)",
            path.display()
        )
        .into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

pub fn write_file(path: &Path, bytes: &[u8], force: bool) -> Result<()> {
    check_target(path, force)?;
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let mut options = OpenOptions::new();
    options.write(true);
    if force {
        options.create(true).truncate(true);
    } else {
        options.create_new(true);
    }
    let mut file = options.open(path)?;
    let result = file
        .write_all(bytes)
        .and_then(|_| file.flush())
        .and_then(|_| file.sync_all());
    drop(file);
    if let Err(error) = result {
        let _ = fs::remove_file(path);
        return Err(error.into());
    }
    Ok(())
}

pub fn saved(path: &Path, bytes: usize) -> Value {
    json!({"path":path.display().to_string(),"bytes":bytes})
}

/// Stage bytes on the same filesystem, then replace the destination in one step.
pub fn write_atomic(path: &Path, bytes: &[u8], replace: bool) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    if replace {
        file.persist(path)?;
    } else {
        file.persist_noclobber(path)?;
    }
    #[cfg(unix)]
    fs::File::open(parent)?.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ss-out-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }
    #[test]
    fn never_overwrites_without_force() {
        let dir = temp("force");
        let file = dir.join("a.png");
        write_file(&file, b"one", false).unwrap();
        assert!(write_file(&file, b"two", false).is_err());
        assert_eq!(fs::read(&file).unwrap(), b"one");
        write_file(&file, b"two", true).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"two");
        assert!(check_target(&dir, true).is_err());
        assert!(check_target(&dir.join("x/"), true).is_err());
        let _ = fs::remove_dir_all(dir);
    }
    #[test]
    fn json_arguments_are_inline_or_files() {
        assert_eq!(json_arg(" [1]").unwrap(), json!([1]));
        let dir = temp("json");
        fs::write(dir.join("p.json"), "{\"a\":1}").unwrap();
        assert_eq!(
            json_arg(dir.join("p.json").to_str().unwrap()).unwrap()["a"],
            1
        );
        assert!(json_arg("{nope").is_err());
        assert!(json_arg(dir.join("missing").to_str().unwrap()).is_err());
        let _ = fs::remove_dir_all(dir);
    }
    #[test]
    fn envelopes_have_one_shape() {
        assert_eq!(success(&json!(1))["ok"], true);
        let f = failure("x", "m", Some(409));
        assert_eq!(
            (f["ok"].clone(), f["error"]["status"].clone()),
            (json!(false), json!(409))
        );
    }
}
