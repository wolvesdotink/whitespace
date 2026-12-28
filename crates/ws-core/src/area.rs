//! The fixed list of places a post can be about: countries, and in 32
//! European countries their regions and towns.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// One place on each line: its id, the id of the place around it, which a
/// country leaves empty, and its name in English and in German.
/// `scripts/areas.mjs` writes it.
const FILE: &str = include_str!("../areas.tsv");

static AREAS: LazyLock<BTreeMap<&'static str, Area>> = LazyLock::new(|| {
    let areas = FILE.lines().filter_map(Area::from_line);
    areas.map(|area| (area.id, area)).collect()
});

/// A place of the list. No signature covers the place of a post.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Area {
    id: &'static str,
    within: &'static str,
    en: &'static str,
    de: &'static str,
}

impl Area {
    fn from_line(line: &'static str) -> Option<Self> {
        let mut fields = line.split('\t');
        Some(Self {
            id: fields.next()?,
            within: fields.next()?,
            en: fields.next()?,
            de: fields.next()?,
        })
    }

    /// The place with this id. `None` also for one that left the list, whose
    /// posts then have no place.
    pub fn from_id(id: &str) -> Option<Self> {
        AREAS.get(id).copied()
    }

    /// Every place, by id.
    pub fn all() -> impl Iterator<Item = Self> {
        AREAS.values().copied()
    }

    /// The word for the place in paths, answers and the database: the code of
    /// ISO 3166 for a country (`de`) and a region (`de-sn`), and the number of
    /// Wikidata for a town (`q2079`).
    pub const fn id(self) -> &'static str {
        self.id
    }

    /// The name in English.
    pub const fn en(self) -> &'static str {
        self.en
    }

    /// The name in German.
    pub const fn de(self) -> &'static str {
        self.de
    }

    /// The place around this one: the region of a town, the country of a
    /// region, and none for a country.
    pub fn within(self) -> Option<Self> {
        Self::from_id(self.within)
    }

    /// This place and every place inside it.
    pub fn with_all_inside(self) -> impl Iterator<Item = Self> {
        Self::all().filter(move |&area| {
            std::iter::successors(Some(area), |inner| inner.within()).any(|outer| outer == self)
        })
    }
}

/// A text in the languages of the app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct InBothLanguages {
    /// German.
    pub de: String,
    /// English.
    pub en: String,
}

/// A place that a post can be about: a country, a region or a town.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AreaView {
    /// The ISO 3166 code of a country (`de`) or a region (`de-sn`), or the
    /// Wikidata number of a town (`q2079`).
    pub id: String,
    /// The id of the place around it. Absent for a country.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub within: Option<String>,
    /// Its name.
    pub name: InBothLanguages,
}

impl From<Area> for AreaView {
    fn from(area: Area) -> Self {
        Self {
            id: area.id().to_owned(),
            within: area.within().map(|around| around.id().to_owned()),
            name: InBothLanguages {
                de: area.de().to_owned(),
                en: area.en().to_owned(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_line_of_the_file_is_a_place_with_two_names_inside_a_country() {
        assert_eq!(Area::all().count(), FILE.lines().count());
        for line in FILE.lines() {
            let fields: Vec<&str> = line.split('\t').collect();
            let [id, within, en, de] = fields[..] else {
                panic!("not four fields: {line}");
            };
            let area = Area::from_id(id).expect("a place for each line");
            let plain = |c: char| matches!(c, 'a'..='z' | '0'..='9' | '-');
            assert!(id.len() >= 2 && id.chars().all(plain), "{line}");
            assert!(!en.is_empty() && !de.is_empty(), "{line}");
            assert_eq!(area.within().map_or("", Area::id), within, "{line}");
            let around = std::iter::successors(Some(area), |inner| inner.within());
            let country = around.take(4).last().expect("the place itself");
            assert_eq!((country.within(), country.id().len()), (None, 2), "{line}");
        }
    }

    #[test]
    fn a_town_is_inside_its_region_and_its_country() {
        let id = |id| Area::from_id(id).expect("a place of the list");
        let leipzig = id("q2079");
        assert_eq!((leipzig.en(), id("de-sn").de()), ("Leipzig", "Sachsen"));
        for around in ["q2079", "de-sn", "de"] {
            assert!(id(around).with_all_inside().any(|area| area == leipzig));
        }
        for elsewhere in ["de-by", "fr", "q1731"] {
            assert!(!id(elsewhere).with_all_inside().any(|area| area == leipzig));
        }
        assert_eq!(Area::from_id("q1"), None);
    }
}
