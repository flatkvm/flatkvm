//! A libvirt machine description, read with roxmltree and edited as text.
//!
//! Editing the text, not a tree, keeps everything this does not know about
//! as pm and libvirt wrote it: only the byte ranges named are replaced.

use std::ops::Range;

use roxmltree::{Document, Node};

use super::error::{Error, Result};

/// The namespace of pm's own metadata in a machine description.
const PM_NAMESPACE: &str = "https://losos-project.github.io/xmlns/pm-machine/1";

/// One change: this range of the text becomes that.
#[derive(Debug)]
pub struct Edit {
    /// What is replaced; empty to insert.
    pub range: Range<usize>,
    /// What replaces it; empty to remove.
    pub text: String,
}

impl Edit {
    /// Replaces `range` with `text`.
    pub fn replace(range: Range<usize>, text: String) -> Edit {
        Edit { range, text }
    }
}

/// A machine description, parsed.
pub struct Description<'a> {
    text: &'a str,
    document: Document<'a>,
}

impl<'a> Description<'a> {
    /// Parses what libvirt gave for a machine.
    pub fn parse(text: &'a str) -> Result<Description<'a>> {
        let document = Document::parse(text)
            .map_err(|error| Error::Template(format!("its description is not XML: {error}")))?;
        Ok(Description { text, document })
    }

    /// The `<domain>` element.
    pub fn domain(&self) -> Node<'_, 'a> {
        self.document.root_element()
    }

    /// The domain's child `name`, if it has one.
    pub fn child(&self, name: &str) -> Option<Node<'_, 'a>> {
        self.domain().children().find(|n| n.has_tag_name(name))
    }

    /// The name of the template pm made the machine from, if it did.
    pub fn template_name(&self) -> Option<&str> {
        self.template_element()?.attribute("name")
    }

    /// pm's `<template>` mark in the metadata, if there is one.
    pub fn template_element(&self) -> Option<Node<'_, 'a>> {
        self.child("metadata")?
            .children()
            .find(|n| n.has_tag_name((PM_NAMESPACE, "machine")))?
            .children()
            .find(|n| n.has_tag_name((PM_NAMESPACE, "template")))
    }

    /// The first element in `devices` of that name with `device` set to
    /// that, which is how libvirt tells a disk from a CD.
    pub fn device(&self, tag: &str, device: &str) -> Option<Node<'_, 'a>> {
        self.child("devices")?
            .children()
            .find(|n| n.has_tag_name(tag) && n.attribute("device") == Some(device))
    }

    /// Every element anywhere below the domain with one of these names.
    pub fn all<'s>(&'s self, tags: &'s [&str]) -> impl Iterator<Item = Node<'s, 'a>> + 's {
        self.domain()
            .descendants()
            .filter(move |n| n.is_element() && tags.iter().any(|t| n.has_tag_name(*t)))
    }

    /// The disk's image file: where it is, and the range of the path.
    pub fn disk_file(disk: Node<'_, '_>) -> Result<(String, Range<usize>)> {
        let source = disk.children().find(|n| n.has_tag_name("source"));
        let file = source.and_then(|s| s.attribute_node("file"));
        match file {
            Some(file) if disk.children().all(|n| !n.has_tag_name("encryption")) => {
                Ok((file.value().to_owned(), file.range_value()))
            }
            Some(_) => Err(Error::Template(
                "its disk is encrypted, which a copy on top of it cannot be".into(),
            )),
            None => Err(Error::Template(
                "its disk is not an image file, which a copy can sit on".into(),
            )),
        }
    }

    /// The text with `edits` made. They must not overlap.
    pub fn edited(&self, mut edits: Vec<Edit>) -> String {
        edits.sort_by_key(|e| std::cmp::Reverse((e.range.start, e.range.end)));
        let mut text = self.text.to_owned();
        for edit in edits {
            text.replace_range(edit.range, &edit.text);
        }
        text
    }
}

/// Escapes text for an XML attribute written with single quotes.
pub fn attribute(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('\'', "&apos;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_finds_what_pm_wrote() {
        let text = "<domain><metadata><pm:machine xmlns:pm='https://losos-project.github.io/xmlns/pm-machine/1'>\
            <pm:template name='losos-flatpak' digest='x'/></pm:machine></metadata>\
            <devices><disk device='cdrom'/><disk device='disk'><source file='/a b.qcow2'/></disk></devices></domain>";
        let d = Description::parse(text).unwrap();
        assert_eq!(d.template_name(), Some("losos-flatpak"));
        let disk = d.device("disk", "disk").unwrap();
        let (path, range) = Description::disk_file(disk).unwrap();
        assert_eq!((path.as_str(), &text[range]), ("/a b.qcow2", "/a b.qcow2"));
    }

    #[test]
    fn edits_apply_from_the_end_and_a_bad_disk_is_refused() {
        let d = Description::parse("<domain><a>1</a><b>2</b></domain>").unwrap();
        let a = d.child("a").unwrap().range();
        let b = d.child("b").unwrap().range();
        let out = d.edited(vec![
            Edit::replace(a, "<a>10</a>".into()),
            Edit::replace(b, String::new()),
        ]);
        assert_eq!(out, "<domain><a>10</a></domain>");
        let d = Description::parse("<domain><disk><source dev='/dev/x'/></disk></domain>").unwrap();
        assert!(Description::disk_file(d.child("disk").unwrap()).is_err());
        assert_eq!(attribute("a'<&"), "a&apos;&lt;&amp;");
    }
}
