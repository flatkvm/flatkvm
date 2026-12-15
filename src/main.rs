//! flatkvm
//! Copyright (C) 2019  Sergio Lopez <slp@sinrega.org>
//!
//! This program is free software: you can redistribute it and/or modify
//! it under the terms of the GNU General Public License as published by
//! the Free Software Foundation, either version 3 of the License, or
//! (at your option) any later version.
//!
//! This program is distributed in the hope that it will be useful,
//! but WITHOUT ANY WARRANTY; without even the implied warranty of
//! MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
//! GNU General Public License for more details.
//!
//! You should have received a copy of the GNU General Public License
//! along with this program. If not, see <http://www.gnu.org/licenses/>.
//!
//! flatkvm: run a Flatpak app isolated inside a per-app KVM machine.
//!
//! Each Flatpak app id maps to its own auto-managed machine; creation, start,
//! shutdown and teardown happen invisibly through libvirt's control plane
//! (`qemu:///system`, through `derisk-libvirt`). No QEMU child process is spawned
//! and no QMP socket is opened here.

use std::collections::HashMap;
use std::env;
use std::fs::{copy, create_dir_all, remove_file};
use std::path::Path;
use std::process::{Command, Stdio, exit};
use std::str::from_utf8;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Sender, channel};
use std::thread;
use std::time::Duration;

use clap::{Arg, ArgAction, Command as ClapCommand, crate_authors, crate_version};
use dbus::arg::{RefArg, Variant};
use dbus::{BusType, Connection};
use log::{debug, error, info};
use regex::Regex;
use x11_clipboard::Clipboard;

use flatkvm_qemu::agent::*;
use flatkvm_qemu::clipboard::*;
use flatkvm_qemu::dbus_codegen::*;
use flatkvm_qemu::dbus_notifications::DbusNotification;
use flatkvm_qemu::runner::{QemuSharedDir, QemuSharedDirType};

use flatkvm::dbus_listener;
use flatkvm::losos::Losos;
use flatkvm::machine;
use flatkvm::message;

/// TODO - This should be obtained from flatpak
const FLATPAK_SYSTEM_DIR: &str = "/var/lib/flatpak";
const FLATPAK_USER_DIR: &str = ".local/share/flatpak";
const FLATPAK_APP_DIR: &str = ".var/app";

/// TODO - This should be configurable
const FLATKVM_APP_DIR: &str = ".var/flatkvm-app";
const FLATKVM_RUN_DIR: &str = ".var/run/flatkvm";
const DEFAULT_TEMPLATE: &str = "/usr/share/flatkvm/template-debian.qcow2";
const DEFAULT_TEMPLATE_DATA: &str = "/usr/share/flatkvm/template-debian-data.qcow2";

#[derive(Eq, PartialEq)]
enum ClipboardMode {
    Auto,
    Discrete,
    Off,
}

struct AgentListener {
    agent: AgentHost,
    sender: Sender<message::Message>,
}

impl AgentListener {
    pub fn new(agent: AgentHost, sender: Sender<message::Message>) -> AgentListener {
        AgentListener { agent, sender }
    }

    pub fn get_and_process_event(&mut self) -> bool {
        match self.agent.get_event().expect("Error listening for events") {
            AgentMessage::AgentAppExitCode(ec) => {
                debug!("Application exited on VM");
                self.sender
                    .send(message::Message::AppExit(ec.code))
                    .unwrap();
            }
            AgentMessage::ClipboardEvent(ce) => {
                debug!("VM sent a clipboard event");
                self.sender
                    .send(message::Message::RemoteClipboardEvent(ce))
                    .unwrap();
            }
            AgentMessage::DbusNotification(dn) => {
                debug!("VM sent a dbus notification");
                self.sender
                    .send(message::Message::RemoteDbusNotification(dn))
                    .unwrap();
            }
            AgentMessage::AgentClosed => {
                debug!("Connection to agent closed");
                self.sender.send(message::Message::AgentClosed).unwrap();
                return false;
            }
            _ => panic!("unexpected event"),
        }
        true
    }
}

/// App-id validation is preserved from upstream flatkvm: we refuse to run an
/// app the local Flatpak installation does not know.
fn verify_flatpak_app(app: &str, usermode: bool) -> Result<(), ()> {
    let mut args = vec!["info"];

    if usermode {
        args.push("--user");
    }

    args.push(app);

    let exit_status = Command::new("flatpak")
        .args(&args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|err| {
            error!("can't execute flatpak: {}", err.to_string());
            exit(-1);
        })?;

    let exit_code = match exit_status.code() {
        Some(code) => code,
        None => -1,
    };

    if exit_code == 0 { Ok(()) } else { Err(()) }
}

fn get_keyboard_layout() -> Result<String, ()> {
    let output = Command::new("setxkbmap")
        .arg("-query")
        .output()
        .map_err(|err| {
            error!("can't execute setxkbmap: {}", err.to_string());
            exit(-1);
        })?;

    let re = Regex::new(r".*layout: +(.*)").unwrap();
    let s: String = String::from_utf8(output.stdout).unwrap();
    match re.captures(&s) {
        Some(caps) => Ok(caps
            .get(1)
            .map_or("".to_string(), |m| m.as_str().to_string())),
        None => Ok("us".to_string()),
    }
}

fn get_xdg_directory(dir: &str) -> Result<String, ()> {
    let output = Command::new("xdg-user-dir")
        .arg(dir)
        .output()
        .expect("can't execute xdg-user-dir");

    match from_utf8(&output.stdout) {
        Ok(p) => {
            if p.is_empty() {
                panic!("Empty output from xdg-user-dir");
            }
            Ok(p.trim_end().to_string())
        }
        Err(e) => panic!("Invalid UTF-8 sequence: {e}"),
    }
}

fn build_cli() -> ClapCommand {
    ClapCommand::new("flatkvm")
        .version(crate_version!())
        .author(crate_authors!())
        .about("Run a flatpak inside a KVM Guest.")
        .arg(
            Arg::new("user")
                .long("user")
                .help("Work on user installations")
                .action(ArgAction::SetTrue),
        )
        .subcommand(
            ClapCommand::new("run")
                .about("Runs an already created flatpak KVM Guest")
                .arg(Arg::new("app").required(true))
                .arg(
                    Arg::new("losos")
                        .long("losos")
                        .help("Run the app in a copy of LosOS's Flatpak machine, with Wayland windows")
                        .action(ArgAction::SetTrue),
                )
                .arg(
                    Arg::new("user")
                        .long("user")
                        .help("Work on user installations")
                        .action(ArgAction::SetTrue),
                )
                .arg(
                    Arg::new("cpus")
                        .long("cpus")
                        .short('c')
                        .help("Number of vCPUs for the VM (default: 1)"),
                )
                .arg(
                    Arg::new("mem")
                        .long("mem")
                        .short('m')
                        .help("Amount of RAM in MBs for the VM (default: 1024)"),
                )
                .arg(
                    Arg::new("xkb-layout")
                        .short('k')
                        .help("XKB layout to be requested on the VM"),
                )
                .arg(
                    Arg::new("no-shutdown")
                        .short('n')
                        .long("no-shutdown")
                        .help("Don't send shutdown signal when app exits")
                        .action(ArgAction::SetTrue),
                )
                .arg(
                    Arg::new("no-audio")
                        .long("no-audio")
                        .help("Disable audio emulation")
                        .action(ArgAction::SetTrue),
                )
                .arg(
                    Arg::new("pulse-client")
                        .long("pulse-client")
                        .short('p')
                        .help("Instruct the app to act as a PulseAudio client")
                        .action(ArgAction::SetTrue),
                )
                .arg(
                    Arg::new("no-network")
                        .long("no-network")
                        .help("Disable network emulation")
                        .action(ArgAction::SetTrue),
                )
                .arg(
                    Arg::new("virgl")
                        .long("virgl")
                        .help("Enable Virgl 3D acceleration")
                        .action(ArgAction::SetTrue),
                )
                .arg(
                    Arg::new("clipboard")
                        .long("clipboard")
                        .short('b')
                        .help("Set clipboard mode: auto (default), discrete, off"),
                )
                .arg(
                    Arg::new("no-dbus-notifications")
                        .long("no-dbus-notifications")
                        .help("Disable D-Bus notifications")
                        .action(ArgAction::SetTrue),
                )
                .arg(
                    Arg::new("volatile")
                        .long("volatile")
                        .short('v')
                        .help("Use a temporary location for app data")
                        .action(ArgAction::SetTrue),
                )
                .arg(
                    Arg::new("public-share")
                        .long("public-share")
                        .short('s')
                        .help("Share Host's xdg-public-share directory with VM")
                        .action(ArgAction::SetTrue),
                )
                .arg(
                    Arg::new("download")
                        .long("download")
                        .short('d')
                        .help("Share Host's xdg-download directory with VM")
                        .action(ArgAction::SetTrue),
                ),
        )
}

fn main() {
    env_logger::init();

    let cmd_args = build_cli().get_matches();
    let home_dir = env::var("HOME").unwrap();
    let flatpak_user_dir = format!("{}/{}", home_dir, FLATPAK_USER_DIR);
    let flatkvm_run_dir = format!("{}/{}", home_dir, FLATKVM_RUN_DIR);
    if !Path::new(&flatkvm_run_dir).exists() {
        create_dir_all(&flatkvm_run_dir).expect("can't create flatkvm run dir");
    }

    if let Some(run_args) = cmd_args.subcommand_matches("run") {
        let usermode = cmd_args.get_flag("user") || run_args.get_flag("user");
        let no_shutdown = run_args.get_flag("no-shutdown");
        let no_dbus_notifications = run_args.get_flag("no-dbus-notifications");
        let public_share = run_args.get_flag("public-share");
        let download = run_args.get_flag("download");
        let pulse_client = run_args.get_flag("pulse-client");
        let appname = run_args.get_one::<String>("app").expect("missing argument");
        let app = machine::sanitize_app_id(appname);

        // LosOS's own mode: the app is installed in the Flatpak machine,
        // not on this host, so nothing below applies to it.
        if run_args.get_flag("losos") {
            exit(Losos::run(&app));
        }

        if verify_flatpak_app(&app, usermode).is_err() {
            error!("can't find flatpak app: {}", app);
            exit(-1);
        }

        let xkb_layout = match run_args.get_one::<String>("xkb-layout") {
            Some(layout) => {
                if layout.len() > 3 {
                    error!("invalid xkb layout");
                    exit(-1);
                }
                layout.to_string()
            }
            None => get_keyboard_layout().unwrap(),
        };

        let flatpak_app_dir = format!("{}/{}/{}", home_dir, FLATPAK_APP_DIR, app);
        if !Path::new(&flatpak_app_dir).exists() {
            create_dir_all(&flatpak_app_dir).expect("can't create flatkvm app dir");
        }
        let flatkvm_app_dir = format!("{}/{}/{}", home_dir, FLATKVM_APP_DIR, app);
        if !Path::new(&flatkvm_app_dir).exists() {
            create_dir_all(&flatkvm_app_dir).expect("can't create flatkvm app dir");
        }

        let domain_name = machine::domain_name(&app);
        let work_dir = format!("{}/{}", flatkvm_run_dir, app);
        let agent_sock_path = format!("{}/agent.sock", work_dir);
        let guest_agent_sock_path = format!("{}/guest-agent.sock", work_dir);

        let cpus: u32 = match run_args.get_one::<String>("cpus") {
            Some(cpus) => cpus.parse().unwrap(),
            None => 1,
        };
        let mem: u32 = match run_args.get_one::<String>("mem") {
            Some(mem) => mem.parse().unwrap(),
            None => 1024,
        };

        let data_disk = format!("{}/{}/{}-disk.qcow2", home_dir, FLATKVM_APP_DIR, app);
        if !Path::new(&data_disk).exists() {
            if Path::new(DEFAULT_TEMPLATE_DATA).exists() {
                copy(DEFAULT_TEMPLATE_DATA, &data_disk).expect("can't copy data template");
            } else {
                let _ = Command::new("qemu-img")
                    .args(["create", "-f", "qcow2", &data_disk, "1G"])
                    .status();
            }
        }

        let mut shared_dirs: Vec<QemuSharedDir> = Vec::new();
        push_shared_dir(
            &mut shared_dirs,
            &app,
            QemuSharedDirType::FlatpakSystemDir,
            FLATPAK_SYSTEM_DIR.to_string(),
            true,
        );
        push_shared_dir(
            &mut shared_dirs,
            &app,
            QemuSharedDirType::FlatpakUserDir,
            flatpak_user_dir.clone(),
            true,
        );

        if public_share {
            let public_dir =
                get_xdg_directory("PUBLICSHARE").expect("can't get XDG public share directory");
            push_shared_dir(
                &mut shared_dirs,
                &app,
                QemuSharedDirType::FlatpakPublicDir,
                public_dir,
                false,
            );
        }
        if download {
            let download_dir =
                get_xdg_directory("DOWNLOAD").expect("can't get XDG download directory");
            push_shared_dir(
                &mut shared_dirs,
                &app,
                QemuSharedDirType::FlatpakDownloadDir,
                download_dir,
                false,
            );
        }

        let volatile = run_args.get_flag("volatile");
        let network = !run_args.get_flag("no-network");
        let audio = !run_args.get_flag("no-audio");
        let virgl = run_args.get_flag("virgl");

        let mut clipboard_mode = ClipboardMode::Auto;
        if let Some(cb) = run_args.get_one::<String>("clipboard") {
            match cb.as_str() {
                "auto" => clipboard_mode = ClipboardMode::Auto,
                "discrete" => clipboard_mode = ClipboardMode::Discrete,
                "off" => clipboard_mode = ClipboardMode::Off,
                _ => {
                    error!("invalid clipboard mode");
                    exit(-1)
                }
            }
        }

        let config = machine::MachineConfig {
            name: domain_name,
            app: app.clone(),
            template: DEFAULT_TEMPLATE.into(),
            app_disk: data_disk.into(),
            work_dir: work_dir.clone().into(),
            vcpu_num: cpus,
            ram_mb: mem,
            network,
            audio,
            virgl,
            volatile,
            agent_sock_path: agent_sock_path.clone().into(),
            guest_agent_sock_path: guest_agent_sock_path.clone().into(),
            flatpak_uid: current_uid(),
        };

        let machine = Arc::new(
            machine::Machine::start(&config, &shared_dirs).expect("can't start libvirt machine"),
        );
        let machine_name = machine.name().to_string();
        debug!("Started libvirt machine: {}", machine_name);

        debug!("Waiting for agent...");
        let mut agent =
            AgentHost::new(agent_sock_path.clone()).expect("can't open agent connection");
        let agent_ready = agent
            .initialize()
            .expect("error initializing agent connection");

        info!("Agent connected, version: {}", agent_ready.version);

        debug!("Sending commands to agent");
        agent
            .request_layout(xkb_layout)
            .expect("error requesting xkb layout");
        for dir in shared_dirs {
            debug!("Requesting mount for shared_dir: {:?}", dir);
            agent.request_mount(dir).expect("error mounting 9p fs");
        }
        agent
            .request_run(
                app.to_string(),
                usermode,
                !no_dbus_notifications,
                public_share,
                download,
                pulse_client,
            )
            .expect("error running app");

        let (clipboard_sender, clipboard_receiver) = channel();
        let cb_used_flag = Arc::new(AtomicBool::new(false));
        if clipboard_mode != ClipboardMode::Off {
            let mut clipboard_listener =
                ClipboardListener::new(clipboard_sender.clone(), cb_used_flag.clone());
            if clipboard_mode == ClipboardMode::Discrete {
                let name = format!("FK{}", std::process::id());
                debug!("Setting clipboard selection name to: {}", name);
                clipboard_listener
                    .set_selection(&name)
                    .expect("can't set clipboard selection name");
                debug!(
                    "Clipboard selection atom: {}",
                    clipboard_listener.get_selection()
                );
            }
            clipboard_listener.spawn_thread();
        }

        let (common_sender, common_receiver) = channel();

        let cb_sender = common_sender.clone();
        thread::spawn(move || {
            loop {
                for msg in &clipboard_receiver {
                    match msg {
                        ClipboardMessage::ClipboardEvent(ce) => {
                            cb_sender
                                .send(message::Message::LocalClipboardEvent(ce))
                                .unwrap();
                        }
                    }
                }
            }
        });

        let mut agent_listener =
            AgentListener::new(agent.try_clone().unwrap(), common_sender.clone());
        thread::spawn(move || {
            loop {
                if !agent_listener.get_and_process_event() {
                    break;
                };
            }
        });

        let exit_sender = common_sender.clone();
        let machine_watch = machine.clone();
        thread::spawn(move || {
            debug!("Waiting for machine to finish");
            loop {
                if machine_watch.has_exited() {
                    break;
                }
                thread::sleep(Duration::from_millis(500));
            }
            exit_sender.send(message::Message::MachineExit).unwrap();
            debug!("Machine finished");
        });

        let dbus_conn = Connection::get_private(BusType::Session).unwrap();
        let dbus_conn_path = dbus_conn.with_path(
            "org.freedesktop.Notifications",
            "/org/freedesktop/Notifications",
            5000,
        );

        thread::spawn(move || {
            dbus_listener::handle_dbus_notifications(common_sender.clone());
        });

        let clipboard = Clipboard::new().unwrap();
        let mut notifications: HashMap<u32, u32> = HashMap::new();
        let mut shutdown_requested = false;

        for msg in common_receiver {
            match msg {
                message::Message::LocalClipboardEvent(ce) => {
                    debug!("Clipboard event: {}", ce.data);
                    agent.send_clipboard_event(ce.data).unwrap();
                }
                message::Message::RemoteClipboardEvent(ce) => {
                    debug!("RemoteClipboard: {}", ce.data);
                    if clipboard_mode != ClipboardMode::Off {
                        cb_used_flag.store(true, Ordering::Relaxed);
                        clipboard
                            .store(
                                clipboard.setter.atoms.clipboard,
                                clipboard.setter.atoms.utf8_string,
                                ce.data.as_bytes(),
                            )
                            .expect("clipboard.store");
                    }
                }
                message::Message::RemoteDbusNotification(dn) => {
                    relay_dbus_notification(
                        &dbus_conn_path,
                        app.clone(),
                        dn,
                        !no_dbus_notifications,
                        &mut notifications,
                    );
                }
                message::Message::DbusNotificationClosed(nc) => {
                    debug!("DbusNotificationClosed: {}", nc.id);
                    if notifications.contains_key(&nc.id) {
                        debug!("We know this ID");
                        agent
                            .send_dbus_notification_closed(notifications[&nc.id], nc.reason)
                            .unwrap();
                        notifications.remove(&nc.id);
                    }
                }
                message::Message::AppExit(ec) => {
                    debug!("AppExit with error code: {}", ec);
                    if !no_shutdown && !shutdown_requested {
                        shutdown_requested = true;
                        machine.shutdown();
                    }
                }
                message::Message::AgentClosed => {
                    debug!("The agent has closed the connection");
                }
                message::Message::MachineExit => {
                    debug!("Machine has shut down");
                    break;
                }
            }
        }

        machine.shutdown();
        machine.destroy();
        machine.cleanup();
        let _ = remove_file(&agent_sock_path);
        let _ = remove_file(&guest_agent_sock_path);
    }

    debug!("Ending!");
}

/// Append a 9p share in the same `shareddirN` tag scheme flatkvm-qemu uses.
fn push_shared_dir(
    dirs: &mut Vec<QemuSharedDir>,
    app_name: &str,
    dir_type: QemuSharedDirType,
    source: String,
    readonly: bool,
) {
    let lastdir = dirs.len();
    dirs.push(QemuSharedDir {
        dir_type,
        app_name: app_name.to_string(),
        source,
        tag: format!("shareddir{}", lastdir),
        readonly,
    });
}

/// Relay a guest notification onto the host session bus, preserving
/// flatkvm's original notification-closed tracking.
fn relay_dbus_notification(
    dbus_conn_path: &dbus::ConnPath<'_, &Connection>,
    app: String,
    dn: DbusNotification,
    enabled: bool,
    notifications: &mut HashMap<u32, u32>,
) {
    debug!("RemoteDbusNotification");
    if !enabled {
        return;
    }

    let actions: Vec<&str> = Vec::new();
    let hints: HashMap<&str, Variant<Box<dyn RefArg>>> = HashMap::new();

    match dbus_conn_path.notify(
        &app,
        0,
        "",
        &dn.summary,
        &dn.body,
        actions,
        hints,
        dn.expire_timeout,
    ) {
        Ok(id) => {
            debug!("new notification id: {}", id);
            notifications.insert(id, dn.id);
        }
        Err(_) => debug!("can't get notification id"),
    }
}

/// Current effective uid passed to the guest (`flatkvm_uid`).
fn current_uid() -> u32 {
    env::var("UID")
        .ok()
        .and_then(|u| u.parse().ok())
        .unwrap_or(1000)
}
