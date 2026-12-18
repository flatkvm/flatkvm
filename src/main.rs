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
use std::fs::create_dir_all;
use std::path::Path;
use std::process::{Command, Stdio, exit};
use std::str::from_utf8;
use std::sync::mpsc::Sender;

use clap::{Arg, ArgAction, Command as ClapCommand, crate_authors, crate_version};
use dbus::Connection;
use dbus::arg::{RefArg, Variant};
use log::{debug, error};
use regex::Regex;

use flatkvm_qemu::agent::{AgentHost, AgentMessage};
use flatkvm_qemu::dbus_codegen::OrgFreedesktopNotifications;
use flatkvm_qemu::dbus_notifications::DbusNotification;

use flatkvm::losos::Losos;
use flatkvm::machine;
use flatkvm::message;

mod session;
use session::Session;

/// TODO - This should be obtained from flatpak
const FLATPAK_SYSTEM_DIR: &str = "/var/lib/flatpak";
const FLATPAK_USER_DIR: &str = ".local/share/flatpak";
const FLATPAK_APP_DIR: &str = ".var/app";

/// TODO - This should be configurable
const FLATKVM_APP_DIR: &str = ".var/flatkvm-app";
const FLATKVM_RUN_DIR: &str = ".var/run/flatkvm";
const DEFAULT_TEMPLATE: &str = "/usr/share/flatkvm/template-debian.qcow2";
const DEFAULT_TEMPLATE_DATA: &str = "/usr/share/flatkvm/template-debian-data.qcow2";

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
            error!("can't execute flatpak: {err}");
            exit(-1);
        })?;

    let exit_code = exit_status.code().unwrap_or(-1);

    if exit_code == 0 { Ok(()) } else { Err(()) }
}

fn get_keyboard_layout() -> String {
    let output = Command::new("setxkbmap")
        .arg("-query")
        .output()
        .unwrap_or_else(|err| {
            error!("can't execute setxkbmap: {err}");
            exit(-1);
        });

    let re = Regex::new(r".*layout: +(.*)").unwrap();
    let s: String = String::from_utf8(output.stdout).unwrap();
    re.captures(&s).map_or_else(
        || "us".to_string(),
        |caps| {
            caps.get(1)
                .map_or(String::new(), |m| m.as_str().to_string())
        },
    )
}

fn get_xdg_directory(dir: &str) -> String {
    let output = Command::new("xdg-user-dir")
        .arg(dir)
        .output()
        .expect("can't execute xdg-user-dir");

    match from_utf8(&output.stdout) {
        Ok(p) => {
            assert!(!p.is_empty(), "Empty output from xdg-user-dir");
            p.trim_end().to_string()
        }
        Err(e) => panic!("Invalid UTF-8 sequence: {e}"),
    }
}

/// A switch named by its long form, with an optional short one.
fn flag(name: &'static str, short: Option<char>, help: &'static str) -> Arg {
    let arg = Arg::new(name)
        .long(name)
        .help(help)
        .action(ArgAction::SetTrue);
    short.map_or(arg.clone(), |c| arg.short(c))
}

fn build_cli() -> ClapCommand {
    ClapCommand::new("flatkvm")
        .version(crate_version!())
        .author(crate_authors!())
        .about("Run a flatpak inside a KVM Guest.")
        .arg(flag("user", None, "Work on user installations"))
        .subcommand(
            ClapCommand::new("run")
                .about("Runs an already created flatpak KVM Guest")
                .arg(Arg::new("app").required(true))
                .arg(flag(
                    "losos",
                    None,
                    "Run the app in a copy of LosOS's Flatpak machine, with Wayland windows",
                ))
                .arg(flag("user", None, "Work on user installations"))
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
                .arg(flag(
                    "no-shutdown",
                    Some('n'),
                    "Don't send shutdown signal when app exits",
                ))
                .arg(flag("no-audio", None, "Disable audio emulation"))
                .arg(flag(
                    "pulse-client",
                    Some('p'),
                    "Instruct the app to act as a PulseAudio client",
                ))
                .arg(flag("no-network", None, "Disable network emulation"))
                .arg(flag("virgl", None, "Enable Virgl 3D acceleration"))
                .arg(
                    Arg::new("clipboard")
                        .long("clipboard")
                        .short('b')
                        .help("Set clipboard mode: auto (default), discrete, off"),
                )
                .arg(flag(
                    "no-dbus-notifications",
                    None,
                    "Disable D-Bus notifications",
                ))
                .arg(flag(
                    "volatile",
                    Some('v'),
                    "Use a temporary location for app data",
                ))
                .arg(flag(
                    "public-share",
                    Some('s'),
                    "Share Host's xdg-public-share directory with VM",
                ))
                .arg(flag(
                    "download",
                    Some('d'),
                    "Share Host's xdg-download directory with VM",
                )),
        )
}

fn main() {
    env_logger::init();

    let cmd_args = build_cli().get_matches();
    let home_dir = env::var("HOME").unwrap();
    let flatkvm_run_dir = format!("{home_dir}/{FLATKVM_RUN_DIR}");
    if !Path::new(&flatkvm_run_dir).exists() {
        create_dir_all(&flatkvm_run_dir).expect("can't create flatkvm run dir");
    }

    if let Some(run_args) = cmd_args.subcommand_matches("run") {
        let app =
            machine::sanitize_app_id(run_args.get_one::<String>("app").expect("missing argument"));
        // LosOS's own mode: the app is installed in the Flatpak machine,
        // not on this host, so nothing else applies to it.
        if run_args.get_flag("losos") {
            exit(Losos::run(&app));
        }
        Session::new(&cmd_args, run_args, home_dir, app).run();
    }

    debug!("Ending!");
}

/// Relay a guest notification onto the host session bus, preserving
/// flatkvm's original notification-closed tracking.
fn relay_dbus_notification(
    dbus_conn_path: &dbus::ConnPath<'_, &Connection>,
    app: &str,
    dn: &DbusNotification,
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
        app,
        0,
        "",
        &dn.summary,
        &dn.body,
        actions,
        hints,
        dn.expire_timeout,
    ) {
        Ok(id) => {
            debug!("new notification id: {id}");
            notifications.insert(id, dn.id);
        }
        Err(_) => debug!("can't get notification id"),
    }
}

/// Current effective uid passed to the guest (`flatkvm_uid`).
pub(crate) fn current_uid() -> u32 {
    env::var("UID")
        .ok()
        .and_then(|u| u.parse().ok())
        .unwrap_or(1000)
}
