//! The Debian-template run: one app in its own machine, with the clipboard,
//! notifications and shutdown relayed between the host and the guest.

mod prepare;
mod relay;

use std::fs::remove_file;
use std::process::exit;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use clap::ArgMatches;
use flatkvm::machine;
use flatkvm_qemu::agent::AgentHost;
use flatkvm_qemu::runner::QemuSharedDir;
use log::{debug, error, info};

use crate::{FLATKVM_RUN_DIR, get_keyboard_layout, verify_flatpak_app};
use relay::{ClipboardMode, Relay};

/// The run's options, read from the command line when asked for.
pub struct Session<'a> {
    top: &'a ArgMatches,
    args: &'a ArgMatches,
    home: String,
    app: String,
}

impl<'a> Session<'a> {
    /// Reads the app and the options of a `run` command.
    #[must_use]
    pub fn new(top: &'a ArgMatches, args: &'a ArgMatches, home: String, app: String) -> Self {
        Self {
            top,
            args,
            home,
            app,
        }
    }

    fn flag(&self, name: &str) -> bool {
        self.args.get_flag(name)
    }

    fn usermode(&self) -> bool {
        self.top.get_flag("user") || self.flag("user")
    }

    fn work_dir(&self) -> String {
        format!("{}/{FLATKVM_RUN_DIR}/{}", self.home, self.app)
    }

    fn agent_sock(&self) -> String {
        format!("{}/agent.sock", self.work_dir())
    }

    fn guest_agent_sock(&self) -> String {
        format!("{}/guest-agent.sock", self.work_dir())
    }

    fn xkb_layout(&self) -> String {
        match self.args.get_one::<String>("xkb-layout") {
            Some(layout) if layout.len() > 3 => {
                error!("invalid xkb layout");
                exit(-1);
            }
            Some(layout) => layout.clone(),
            None => get_keyboard_layout(),
        }
    }

    fn number(&self, name: &str, default: u32) -> u32 {
        self.args
            .get_one::<String>(name)
            .map_or(default, |text| text.parse().unwrap())
    }

    fn connect_agent(&self, shared_dirs: Vec<QemuSharedDir>, xkb_layout: String) -> AgentHost {
        debug!("Waiting for agent...");
        let mut agent = AgentHost::new(self.agent_sock()).expect("can't open agent connection");
        let ready = agent
            .initialize()
            .expect("error initializing agent connection");
        info!("Agent connected, version: {}", ready.version);

        debug!("Sending commands to agent");
        agent
            .request_layout(xkb_layout)
            .expect("error requesting xkb layout");
        for dir in shared_dirs {
            debug!("Requesting mount for shared_dir: {dir:?}");
            agent.request_mount(dir).expect("error mounting 9p fs");
        }
        agent
            .request_run(
                self.app.clone(),
                self.usermode(),
                !self.flag("no-dbus-notifications"),
                self.flag("public-share"),
                self.flag("download"),
                self.flag("pulse-client"),
            )
            .expect("error running app");
        agent
    }

    /// Runs the app in its machine until the machine is gone.
    pub fn run(&self) {
        if verify_flatpak_app(&self.app, self.usermode()).is_err() {
            error!("can't find flatpak app: {}", self.app);
            exit(-1);
        }
        let xkb_layout = self.xkb_layout();
        self.make_app_dirs();
        let shared_dirs = self.shared_dirs();
        let mode = ClipboardMode::parse(self.args.get_one::<String>("clipboard"));
        let config = self.config();

        let machine = Arc::new(
            machine::Machine::start(&config, &shared_dirs).expect("can't start libvirt machine"),
        );
        debug!("Started libvirt machine: {}", machine.name());

        let mut agent = self.connect_agent(shared_dirs, xkb_layout);
        let clipboard_used = Arc::new(AtomicBool::new(false));
        let clipboard = Relay::start_clipboard(&mode, &clipboard_used);
        let receiver = Relay::spawn_forwarders(&mut agent, &machine, clipboard);
        Relay {
            machine: machine.clone(),
            agent,
            receiver,
            clipboard_used,
            clipboard_mode: mode,
            app: self.app.clone(),
            notifications: !self.flag("no-dbus-notifications"),
            shutdown_on_exit: !self.flag("no-shutdown"),
        }
        .run();

        machine.shutdown();
        machine.destroy();
        machine.cleanup();
        let _ = remove_file(self.agent_sock());
        let _ = remove_file(self.guest_agent_sock());
    }
}
