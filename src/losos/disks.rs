//! The two disks an app's machine has: one thrown away, one kept.

use std::{
    ffi::OsStr,
    fs,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
    process::Command,
};

use super::error::{Error, Result};

/// Where disks are kept. Libvirt's QEMU runs as a user of its own, so
/// nowhere under a person's home or `/run/user` will do; the directory is
/// the sticky, world-writable kind `/tmp` is, and each person has a
/// folder in it that only they can write.
const ROOT: &str = "/var/lib/flatkvm";

/// How big a new private disk may grow; it takes space as it is written.
const PRIVATE_SIZE: &str = "16G";

/// An app machine's disks.
pub struct Disks {
    /// Thrown away with the machine: the template's disk plus what this
    /// run changed.
    pub root: PathBuf,
    /// Kept between runs: what the app stores.
    pub private: PathBuf,
}

impl Disks {
    /// Makes the person's folder if there is none, takes away the root
    /// disks of runs that died, and makes this run's and, the first time,
    /// the app's private disk.
    pub fn prepare(app: &str, template: &Path) -> Result<Disks> {
        let dir = Path::new(ROOT).join(Disks::owner()?.to_string());
        Disks::folder(&dir)?;
        Disks::sweep(&dir);
        let root = dir.join(format!("{app}.{}.root.qcow2", std::process::id()));
        Disks::qemu_img(&[
            "create".as_ref(),
            "-f".as_ref(),
            "qcow2".as_ref(),
            "-b".as_ref(),
            template.as_os_str(),
            "-F".as_ref(),
            "qcow2".as_ref(),
            root.as_os_str(),
        ])?;
        let private = dir.join(format!("{app}.private.qcow2"));
        if !private.exists() {
            Disks::qemu_img(&[
                "create".as_ref(),
                "-f".as_ref(),
                "qcow2".as_ref(),
                private.as_os_str(),
                PRIVATE_SIZE.as_ref(),
            ])?;
        }
        Ok(Disks { root, private })
    }

    /// The person running this: whoever owns the process's own folder.
    fn owner() -> Result<u32> {
        Ok(fs::metadata("/proc/self")
            .map_err(|e| Error::Tool(format!("cannot tell who runs this: {e}")))?
            .uid())
    }

    /// Makes `dir` readable to anyone, so QEMU can reach what is in it, and
    /// writable only by its owner, refusing one somebody else made first.
    fn folder(dir: &Path) -> Result<()> {
        if let Some(parent) = dir.parent() {
            fs::DirBuilder::new()
                .mode(0o1777)
                .recursive(true)
                .create(parent)
                .ok();
        }
        match fs::DirBuilder::new().mode(0o711).create(dir) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let meta = fs::metadata(dir).map_err(|e| Error::Tool(e.to_string()))?;
                if meta.uid() == Disks::owner()? && meta.mode() & 0o022 == 0 {
                    Ok(())
                } else {
                    Err(Error::Tool(format!(
                        "{} is not this person's own folder",
                        dir.display()
                    )))
                }
            }
            Err(e) => Err(Error::Tool(format!("cannot make {}: {e}", dir.display()))),
        }
    }

    /// Removes the root disks of runs whose process is gone.
    fn sweep(dir: &Path) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let pid = name
                .strip_suffix(".root.qcow2")
                .and_then(|n| n.rsplit('.').next());
            if pid.is_some_and(|p| !Path::new("/proc").join(p).exists()) {
                fs::remove_file(entry.path()).ok();
            }
        }
    }

    fn qemu_img(args: &[&OsStr]) -> Result<()> {
        let output = Command::new("qemu-img")
            .args(args)
            .output()
            .map_err(|e| Error::Tool(format!("cannot run qemu-img: {e}")))?;
        if output.status.success() {
            return Ok(());
        }
        let said = String::from_utf8_lossy(&output.stderr);
        Err(Error::Tool(format!("qemu-img failed: {}", said.trim())))
    }
}

impl Drop for Disks {
    fn drop(&mut self) {
        fs::remove_file(&self.root).ok();
    }
}
