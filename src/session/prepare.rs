//! What a run needs on disk before its machine starts: the app's directories,
//! its data disk, the shared folders and the machine's configuration.

use std::fs::{copy, create_dir_all};
use std::path::Path;
use std::process::Command;

use flatkvm::machine;
use flatkvm_qemu::runner::{QemuSharedDir, QemuSharedDirType};

use super::Session;
use crate::{
    DEFAULT_TEMPLATE, DEFAULT_TEMPLATE_DATA, FLATKVM_APP_DIR, FLATPAK_APP_DIR, FLATPAK_SYSTEM_DIR,
    FLATPAK_USER_DIR, get_xdg_directory,
};

impl Session<'_> {
    pub(super) fn make_app_dirs(&self) {
        for dir in [FLATPAK_APP_DIR, FLATKVM_APP_DIR] {
            let path = format!("{}/{dir}/{}", self.home, self.app);
            if !Path::new(&path).exists() {
                create_dir_all(&path).expect("can't create flatkvm app dir");
            }
        }
    }

    pub(super) fn data_disk(&self) -> String {
        let disk = format!("{}/{FLATKVM_APP_DIR}/{}-disk.qcow2", self.home, self.app);
        if !Path::new(&disk).exists() {
            if Path::new(DEFAULT_TEMPLATE_DATA).exists() {
                copy(DEFAULT_TEMPLATE_DATA, &disk).expect("can't copy data template");
            } else {
                let _ = Command::new("qemu-img")
                    .args(["create", "-f", "qcow2", &disk, "1G"])
                    .status();
            }
        }
        disk
    }

    pub(super) fn push_shared_dir(
        &self,
        dirs: &mut Vec<QemuSharedDir>,
        dir_type: QemuSharedDirType,
        source: String,
        readonly: bool,
    ) {
        let tag = format!("shareddir{}", dirs.len());
        dirs.push(QemuSharedDir {
            dir_type,
            app_name: self.app.clone(),
            source,
            tag,
            readonly,
        });
    }

    pub(super) fn shared_dirs(&self) -> Vec<QemuSharedDir> {
        let mut dirs = Vec::new();
        let user_dir = format!("{}/{FLATPAK_USER_DIR}", self.home);
        self.push_shared_dir(
            &mut dirs,
            QemuSharedDirType::FlatpakSystemDir,
            FLATPAK_SYSTEM_DIR.to_string(),
            true,
        );
        self.push_shared_dir(&mut dirs, QemuSharedDirType::FlatpakUserDir, user_dir, true);
        if self.flag("public-share") {
            let dir = get_xdg_directory("PUBLICSHARE");
            self.push_shared_dir(&mut dirs, QemuSharedDirType::FlatpakPublicDir, dir, false);
        }
        if self.flag("download") {
            let dir = get_xdg_directory("DOWNLOAD");
            self.push_shared_dir(&mut dirs, QemuSharedDirType::FlatpakDownloadDir, dir, false);
        }
        dirs
    }

    pub(super) fn config(&self) -> machine::MachineConfig {
        machine::MachineConfig {
            name: machine::domain_name(&self.app),
            app: self.app.clone(),
            template: DEFAULT_TEMPLATE.into(),
            app_disk: self.data_disk().into(),
            work_dir: self.work_dir().into(),
            vcpu_num: self.number("cpus", 1),
            ram_mb: self.number("mem", 1024),
            network: !self.flag("no-network"),
            audio: !self.flag("no-audio"),
            virgl: self.flag("virgl"),
            data: machine::DataDisk::from(self.flag("volatile")),
            agent_sock_path: self.agent_sock().into(),
            guest_agent_sock_path: self.guest_agent_sock().into(),
            flatpak_uid: crate::current_uid(),
        }
    }
}
