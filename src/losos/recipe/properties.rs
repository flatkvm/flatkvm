//! Properties of a copy's description, checked with tear on generated names
//! and paths: whatever they hold, the copy says exactly them and nothing of
//! the template's own identity.

use std::path::PathBuf;

use roxmltree::Document;
use tear_pbt::prelude::*;

use super::{Accel, Recipe, tests::TEMPLATE};

/// XML 1.0 has no control characters, nor U+FFFE and U+FFFF.
fn xml_text(text: &str) -> bool {
    text.chars()
        .all(|c| !c.is_control() && !matches!(c, '\u{fffe}' | '\u{ffff}'))
}

#[tear_pbt::test(runs = 200)]
fn the_copy_names_exactly_the_disks_and_name_it_was_given(
    cx: &mut PropCx,
    name: String,
    root: String,
    private: String,
) {
    cx.filter(xml_text(&name) && xml_text(&root) && xml_text(&private));
    let (root, private) = (PathBuf::from(root), PathBuf::from(private));
    let xml = Recipe {
        name: &name,
        root: &root,
        private: &private,
        accel: Accel::Kvm,
    }
    .cook(TEMPLATE);
    prop_assert!(xml.is_ok(), "{xml:?}");
    let xml = xml.unwrap();
    let document = Document::parse(&xml);
    prop_assert!(document.is_ok(), "{document:?} for {xml}");
    let document = document.unwrap();
    let files: Vec<_> = document
        .descendants()
        .filter(|n| n.has_tag_name("disk"))
        .filter_map(|disk| disk.children().find(|n| n.has_tag_name("source")))
        .filter_map(|source| source.attribute("file"))
        .collect();
    prop_assert_eq!(files, [root.to_str().unwrap(), private.to_str().unwrap()]);
    let text = document.descendants().find(|n| n.has_tag_name("name"));
    prop_assert_eq!(text.and_then(|n| n.text()).unwrap_or(""), name.as_str());
    prop_assert!(document.descendants().all(|n| !n.has_tag_name("uuid")));
}
