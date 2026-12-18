//! What runs while the app does: the clipboard, notifications and shutdown
//! relayed between the guest's agent and the host.

use std::collections::HashMap;
use std::process::exit;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::Duration;

use dbus::{BusType, Connection};
use flatkvm::{dbus_listener, machine, message};
use flatkvm_qemu::agent::AgentHost;
use flatkvm_qemu::clipboard::{ClipboardListener, ClipboardMessage};
use log::{debug, error};
use x11_clipboard::Clipboard;

use crate::{AgentListener, relay_dbus_notification};

#[derive(Eq, PartialEq)]
pub enum ClipboardMode {
    Auto,
    Discrete,
    Off,
}

impl ClipboardMode {
    pub fn parse(text: Option<&String>) -> Self {
        match text.map(String::as_str) {
            None | Some("auto") => Self::Auto,
            Some("discrete") => Self::Discrete,
            Some("off") => Self::Off,
            Some(_) => {
                error!("invalid clipboard mode");
                exit(-1)
            }
        }
    }
}

/// What the event loop listens to and relays between.
pub struct Relay {
    pub machine: Arc<machine::Machine>,
    pub agent: AgentHost,
    pub receiver: Receiver<message::Message>,
    pub clipboard_used: Arc<AtomicBool>,
    pub clipboard_mode: ClipboardMode,
    pub app: String,
    pub notifications: bool,
    pub shutdown_on_exit: bool,
}

impl Relay {
    pub fn start_clipboard(
        mode: &ClipboardMode,
        used: &Arc<AtomicBool>,
    ) -> Receiver<ClipboardMessage> {
        let (sender, receiver) = channel();
        if *mode != ClipboardMode::Off {
            let mut listener = ClipboardListener::new(sender, used.clone());
            if *mode == ClipboardMode::Discrete {
                let name = format!("FK{}", std::process::id());
                debug!("Setting clipboard selection name to: {name}");
                listener
                    .set_selection(&name)
                    .expect("can't set clipboard selection name");
                debug!("Clipboard selection atom: {}", listener.get_selection());
            }
            listener.spawn_thread();
        }
        receiver
    }

    pub fn spawn_forwarders(
        agent: &mut AgentHost,
        machine: &Arc<machine::Machine>,
        clipboard: Receiver<ClipboardMessage>,
    ) -> Receiver<message::Message> {
        let (sender, receiver) = channel();

        let to_main = sender.clone();
        thread::spawn(move || {
            loop {
                for ClipboardMessage::ClipboardEvent(event) in &clipboard {
                    to_main
                        .send(message::Message::LocalClipboardEvent(event))
                        .unwrap();
                }
            }
        });

        let mut listener = AgentListener::new(agent.try_clone().unwrap(), sender.clone());
        thread::spawn(move || while listener.get_and_process_event() {});

        let exit_sender: Sender<message::Message> = sender.clone();
        let watched = machine.clone();
        thread::spawn(move || {
            debug!("Waiting for machine to finish");
            while !watched.has_exited() {
                thread::sleep(Duration::from_millis(500));
            }
            exit_sender.send(message::Message::MachineExit).unwrap();
            debug!("Machine finished");
        });

        thread::spawn(move || dbus_listener::handle_dbus_notifications(&sender));
        receiver
    }

    /// Relays between the guest and the host until the machine exits.
    pub fn run(mut self) {
        let dbus_conn = Connection::get_private(BusType::Session).unwrap();
        let notifier = dbus_conn.with_path(
            "org.freedesktop.Notifications",
            "/org/freedesktop/Notifications",
            5000,
        );
        let clipboard = Clipboard::new().unwrap();
        let mut notifications: HashMap<u32, u32> = HashMap::new();
        let mut shutdown_requested = false;

        for msg in &self.receiver {
            match msg {
                message::Message::LocalClipboardEvent(ce) => {
                    debug!("Clipboard event: {}", ce.data);
                    self.agent.send_clipboard_event(ce.data).unwrap();
                }
                message::Message::RemoteClipboardEvent(ce) => {
                    debug!("RemoteClipboard: {}", ce.data);
                    if self.clipboard_mode != ClipboardMode::Off {
                        self.clipboard_used.store(true, Ordering::Relaxed);
                        clipboard
                            .store(
                                clipboard.setter.atoms.clipboard,
                                clipboard.setter.atoms.utf8_string,
                                ce.data.as_bytes(),
                            )
                            .expect("clipboard.store");
                    }
                }
                message::Message::RemoteDbusNotification(dn) => relay_dbus_notification(
                    &notifier,
                    &self.app,
                    &dn,
                    self.notifications,
                    &mut notifications,
                ),
                message::Message::DbusNotificationClosed(nc) => {
                    debug!("DbusNotificationClosed: {}", nc.id);
                    if let Some(id) = notifications.remove(&nc.id) {
                        debug!("We know this ID");
                        self.agent
                            .send_dbus_notification_closed(id, nc.reason)
                            .unwrap();
                    }
                }
                message::Message::AppExit(ec) => {
                    debug!("AppExit with error code: {ec}");
                    if self.shutdown_on_exit && !shutdown_requested {
                        shutdown_requested = true;
                        self.machine.shutdown();
                    }
                }
                message::Message::AgentClosed => debug!("The agent has closed the connection"),
                message::Message::MachineExit => {
                    debug!("Machine has shut down");
                    break;
                }
            }
        }
    }
}
