//! The machine Flatpak runs in, which every app's machine is a copy of.

use std::path::PathBuf;

use derisk_libvirt::{Connection, Domain};

use super::{
    error::{Error, Result},
    xml::Description,
};

/// The name of the template the Flatpak machine is made from, which is
/// what derisk's Settings finds it by too.
const FLATPAK_TEMPLATE: &str = "losos-flatpak";

/// The Flatpak machine, as libvirt describes it.
pub struct Template {
    /// Its description, to be copied.
    pub xml: String,
    /// Its disk image, which copies sit on.
    pub disk: PathBuf,
}

impl Template {
    /// Finds the first machine made from the Flatpak template and checks
    /// that it is off: a disk that changes under the copies sitting on it
    /// would corrupt them.
    pub fn find(connection: &Connection) -> Result<Template> {
        for domain in connection.list_all_domains()? {
            let xml = connection.domain_xml(&domain)?;
            let description = Description::parse(&xml)?;
            if description.template_name() != Some(FLATPAK_TEMPLATE) {
                continue;
            }
            if connection.domain_is_active(&domain)? {
                return Err(Template::running(&domain));
            }
            let disk = description
                .device("disk", "disk")
                .ok_or_else(|| Error::Template("the Flatpak machine has no disk".into()))?;
            let (file, _) = Description::disk_file(disk)?;
            return Ok(Template {
                disk: PathBuf::from(file),
                xml,
            });
        }
        Err(Error::Template(format!(
            "no machine is made from the {FLATPAK_TEMPLATE} template"
        )))
    }

    fn running(domain: &Domain) -> Error {
        Error::Template(format!(
            "the Flatpak machine {} is running, and apps are copies of its disk: \
             shut it down first",
            domain.name
        ))
    }
}
