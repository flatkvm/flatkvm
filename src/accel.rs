//! What runs a machine's CPU: KVM, or QEMU's software emulation (TCG)
//! when the host has no KVM, as in a container or a nested virtual machine.

use std::{env, path::Path};

/// How a machine's CPU is run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Accel {
    /// The host's hardware virtualisation, through `/dev/kvm`.
    Kvm,
    /// QEMU's own emulation: slow, but it needs nothing from the host.
    Tcg,
}

impl Accel {
    /// KVM when `/dev/kvm` exists, TCG when not. `FLATKVM_ACCEL=tcg` or
    /// `kvm` decides instead, for testing the other way.
    #[must_use]
    pub fn detect() -> Accel {
        let forced = env::var("FLATKVM_ACCEL").ok();
        Accel::choose(forced.as_deref(), Path::new("/dev/kvm").exists())
    }

    /// The choice, given what was forced and whether the host has KVM.
    #[must_use]
    pub fn choose(forced: Option<&str>, kvm_present: bool) -> Accel {
        match forced {
            Some("tcg") => Accel::Tcg,
            Some("kvm") => Accel::Kvm,
            _ if kvm_present => Accel::Kvm,
            _ => Accel::Tcg,
        }
    }

    /// The `type` libvirt gives a `<domain>` that runs this way.
    #[must_use]
    pub fn domain_type(self) -> &'static str {
        match self {
            Accel::Kvm => "kvm",
            Accel::Tcg => "qemu",
        }
    }

    /// The `<cpu>` element: the host's own CPU under KVM, and the most
    /// capable one QEMU emulates under TCG, which cannot pass a host's on.
    #[must_use]
    pub fn cpu(self) -> &'static str {
        match self {
            Accel::Kvm => "<cpu mode='host-passthrough'/>",
            Accel::Tcg => "<cpu mode='maximum'/>",
        }
    }

    /// How many times longer than on KVM a boot is given.
    #[must_use]
    pub fn patience(self) -> u32 {
        match self {
            Accel::Kvm => 1,
            Accel::Tcg => 8,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Accel;

    #[test]
    fn kvm_is_used_when_it_is_there_and_tcg_when_it_is_not() {
        assert_eq!(Accel::choose(None, true), Accel::Kvm);
        assert_eq!(Accel::choose(None, false), Accel::Tcg);
    }

    #[test]
    fn what_is_forced_wins_and_nonsense_is_ignored() {
        assert_eq!(Accel::choose(Some("tcg"), true), Accel::Tcg);
        assert_eq!(Accel::choose(Some("kvm"), false), Accel::Kvm);
        assert_eq!(Accel::choose(Some("hvf"), true), Accel::Kvm);
        assert_eq!(Accel::choose(Some("hvf"), false), Accel::Tcg);
    }

    #[test]
    fn tcg_gets_a_cpu_it_can_emulate_and_more_time() {
        assert_eq!(Accel::Tcg.domain_type(), "qemu");
        assert!(!Accel::Tcg.cpu().contains("passthrough"));
        assert!(Accel::Tcg.patience() > Accel::Kvm.patience());
    }
}
