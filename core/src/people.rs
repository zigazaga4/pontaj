//! The same person under different names. The tachograph card has the whole name ("SAIU IONUT-STEFAN"), Categoria B and the
//! staff lists often fewer names ("SAIU STEFAN"), sometimes in another order or with another spelling. Many are found on their
//! own ([`find_person`]); the rest the office links by hand, in the settings ([`crate::settings::Settings::same_people`]), and from
//! then on the linked names are one person in every month: one row in the Excel file, as if they were written the same.

use serde::{Deserialize, Serialize};

use crate::timesheet::{display_name, find_person};

/// Names the office said belong to one person (two or more, as written in the lists they come from).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SamePerson {
    pub names: Vec<String>,
}

fn plain(name: &str) -> String {
    display_name(name, true)
}

/// The link `name` is part of.
fn link_of<'a>(links: &'a [SamePerson], name: &str) -> Option<&'a SamePerson> {
    let own = plain(name);
    links.iter().find(|link| link.names.iter().any(|n| plain(n) == own))
}

/// What a name is compared by: the first name of its link (so every name of a link gives the same), else the name itself, both
/// the way [`display_name`] writes them.
pub fn key(links: &[SamePerson], name: &str) -> String {
    link_of(links, name).and_then(|link| link.names.first()).map_or_else(|| plain(name), |first| plain(first))
}

/// Did the office link the two names (or are they written the same)?
pub fn linked(links: &[SamePerson], a: &str, b: &str) -> bool {
    key(links, a) == key(links, b)
}

/// The position of `name` among `names`: a name the office linked to it (or the same name) first, else what [`find_person`]
/// finds on its own.
pub fn find<'a>(links: &[SamePerson], name: &str, names: impl IntoIterator<Item = &'a str>) -> Option<usize> {
    let names: Vec<&str> = names.into_iter().collect();
    let own = key(links, name);
    names.iter().position(|other| key(links, other) == own).or_else(|| find_person(name, names.iter().copied()))
}

/// Links two names: the links that hold either of them become one.
pub fn link(links: &mut Vec<SamePerson>, a: &str, b: &str) {
    if plain(a).is_empty() || plain(b).is_empty() || linked(links, a, b) {
        return;
    }
    let (with, others): (Vec<SamePerson>, Vec<SamePerson>) = std::mem::take(links).into_iter().partition(|link| link.names.iter().any(|n| plain(n) == plain(a) || plain(n) == plain(b)));
    let mut names: Vec<String> = with.into_iter().flat_map(|link| link.names).collect();
    for name in [a, b] {
        if !names.iter().any(|n| plain(n) == plain(name)) {
            names.push(name.trim().to_string());
        }
    }
    *links = others;
    links.push(SamePerson { names });
}

/// Takes `name` out of its link; a link left with one name is no link any more.
pub fn unlink(links: &mut Vec<SamePerson>, name: &str) {
    let own = plain(name);
    for link in links.iter_mut() {
        link.names.retain(|n| plain(n) != own);
    }
    links.retain(|link| link.names.len() >= 2);
}

/// Could the two names be one person the lists write differently? They share the family name: the first word of one of them is
/// a word of the other (accents, capitals and hyphens aside).
pub fn alike(a: &str, b: &str) -> bool {
    let words = |name: &str| plain(name).split(|c: char| c.is_whitespace() || c == '-').filter(|w| w.len() >= 3).map(String::from).collect::<Vec<_>>();
    let (a, b) = (words(a), words(b));
    let first_in = |x: &[String], y: &[String]| x.first().is_some_and(|w| y.contains(w));
    !a.is_empty() && !b.is_empty() && (first_in(&a, &b) || first_in(&b, &a))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linked_names_are_one_person_in_any_writing() {
        let mut links = Vec::new();
        link(&mut links, "Saiu Ștefan", "SAIU IONUT-STEFAN");
        assert!(linked(&links, "SAIU STEFAN", "Saiu Ionut-Stefan"));
        assert!(!linked(&links, "SAIU STEFAN", "SAIU MARIUS"));
        assert_eq!(find(&links, "saiu stefan", ["POPA ION", "SAIU IONUT-STEFAN"]), Some(1));
        // A third name joins the same person; linking it again changes nothing.
        link(&mut links, "Saiu I. Stefan", "Saiu Stefan");
        link(&mut links, "Saiu I. Stefan", "Saiu Stefan");
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].names.len(), 3);
    }

    #[test]
    fn two_links_with_a_name_in_common_become_one_and_unlinking_takes_one_name_out() {
        let mut links = Vec::new();
        link(&mut links, "A B", "A B C");
        link(&mut links, "X Y", "X Y Z");
        link(&mut links, "A B", "X Y");
        assert_eq!(links.len(), 1);
        assert!(linked(&links, "A B C", "X Y Z"));
        unlink(&mut links, "X Y Z");
        assert!(!linked(&links, "A B C", "X Y Z"));
        assert!(linked(&links, "A B C", "X Y"));
        unlink(&mut links, "A B");
        unlink(&mut links, "A B C");
        assert!(links.is_empty(), "a link of one name is gone: {links:?}");
    }

    #[test]
    fn without_a_link_find_still_finds_the_shorter_name_on_its_own() {
        assert_eq!(find(&[], "BALTA STEFAN", ["BALTA IONEL-STEFAN"]), Some(0));
        assert_eq!(find(&[], "SAIU STEFAN", ["SAIU MARIUS"]), None);
    }

    #[test]
    fn names_with_the_same_family_name_look_alike() {
        assert!(alike("Saiu Stefan", "SAIU IONUT"));
        assert!(alike("Stefan Saiu", "SAIU IONUT"), "the family name first in one of them is enough");
        assert!(!alike("Popa Ion", "Ionescu Ion"));
    }
}
