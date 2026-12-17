//! Properties of what flatkvm builds from names and paths it does not choose,
//! checked with tear on many generated inputs; a failure is shrunk to the
//! smallest input and comes with a token (`PBT_REPLAY=tpbt2_...`) that
//! replays it.

use std::path::PathBuf;

use flatkvm::losos::Run;
use flatkvm::machine::{self, DataDisk, MachineConfig};
use flatkvm_qemu::runner::{QemuSharedDir, QemuSharedDirType};
use roxmltree::Document;
use tear_pbt::prelude::*;

fn config(app: &str, dir: &str) -> MachineConfig {
    MachineConfig {
        name: machine::domain_name(app),
        app: app.to_string(),
        template: PathBuf::from(dir).join("template.qcow2"),
        app_disk: PathBuf::from(dir).join("disk.qcow2"),
        work_dir: PathBuf::from(dir).join("run"),
        vcpu_num: 1,
        ram_mb: 1024,
        network: true,
        audio: true,
        virgl: false,
        data: DataDisk::Persistent,
        agent_sock_path: PathBuf::from(dir).join("agent.sock"),
        guest_agent_sock_path: PathBuf::from(dir).join("guest-agent.sock"),
        flatpak_uid: 1000,
    }
}

fn share(source: &str, tag: usize, readonly: bool) -> QemuSharedDir {
    QemuSharedDir {
        dir_type: QemuSharedDirType::FlatpakPublicDir,
        app_name: "app".to_string(),
        source: source.to_string(),
        tag: format!("shareddir{tag}"),
        readonly,
    }
}

#[tear_pbt::test(runs = 200)]
fn sanitizing_keeps_only_what_precedes_the_first_slash(app: String) {
    let clean = machine::sanitize_app_id(&app);
    prop_assert!(!clean.contains('/'));
    prop_assert!(app.starts_with(&clean));
    prop_assert_eq!(machine::sanitize_app_id(&clean), clean);
}

#[tear_pbt::test(runs = 200)]
fn a_machine_name_is_safe_whatever_the_app_id_is(app: String) {
    let name = machine::domain_name(&app);
    prop_assert!(name.starts_with("flatkvm-"));
    prop_assert_eq!(name.chars().count(), "flatkvm-".len() + app.chars().count());
    let safe = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
    prop_assert!(name.chars().all(safe), "{name:?}");
}

#[tear_pbt::test(runs = 200)]
fn an_app_id_the_losos_mode_accepts_is_a_machine_name_as_it_is(app: String) {
    if Run::new(&app).is_ok() {
        prop_assert_eq!(machine::domain_name(&app), format!("flatkvm-{app}"));
        prop_assert!(!app.starts_with('.') && !app.contains('/'));
    }
}

/// Paths and ids come from the person's home and Flatpak; whatever they hold
/// must stay data in the machine's description. XML 1.0 cannot carry control
/// characters or U+FFFE and U+FFFF at all, so those are left out of what is
/// generated; libvirt refuses a description with one, which is loud enough.
#[tear_pbt::test(runs = 200)]
fn the_machine_description_keeps_what_it_is_given_as_data(
    cx: &mut PropCx,
    app: String,
    dir: String,
    shares: Vec<(String, bool)>,
) {
    let text = |s: &String| {
        s.chars()
            .all(|c| !c.is_control() && !matches!(c, '\u{fffe}' | '\u{ffff}'))
    };
    cx.filter(text(&app) && text(&dir) && shares.iter().all(|(s, _)| text(s)));
    let shared: Vec<_> = shares
        .iter()
        .enumerate()
        .map(|(i, (source, readonly))| share(source, i, *readonly))
        .collect();
    let xml = machine::domain_xml(
        &config(&app, &dir),
        &PathBuf::from(&dir).join("root"),
        &shared,
    );
    let document = Document::parse(&xml);
    prop_assert!(document.is_ok(), "{document:?} for {xml}");
    let document = document.unwrap();
    let filesystems: Vec<_> = document
        .descendants()
        .filter(|n| n.has_tag_name("filesystem"))
        .collect();
    prop_assert_eq!(filesystems.len(), shared.len());
    for (node, want) in filesystems.iter().zip(&shared) {
        let source = node.children().find(|n| n.has_tag_name("source"));
        prop_assert_eq!(
            source.and_then(|n| n.attribute("dir")),
            Some(want.source.as_str())
        );
    }
    let name = document.descendants().find(|n| n.has_tag_name("name"));
    let want = machine::domain_name(&app);
    prop_assert_eq!(name.and_then(|n| n.text()), Some(want.as_str()));
}
