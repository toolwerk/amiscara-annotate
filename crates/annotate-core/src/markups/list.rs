//! The list of the annotations of a document with its filters (`docs/app.md`, section
//! „Annotationsliste und Lesezeichen“): by kind, color, tag and author. The values of one
//! filter join with „or“, the filters with „and“; an empty filter does not narrow. Every
//! value of a filter comes with the number of annotations that have it, counted over all,
//! so that a value does not vanish while it is chosen.
//!
//! Pure: the shell hands in the items in the order it shows them, the result names the
//! visible ones in that order.

use annotate_model::{ObjectId, StyleKind};

use super::{Bookmark, Markup};

/// Kind of an annotation as the list groups it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum KindGroup {
    Highlight,
    Underline,
    Strikeout,
    Squiggly,
    Note,
    Textbox,
    /// Rectangle, ellipse, line, arrow, polygon and cloud.
    Shape,
    Ink,
    Bookmark,
    /// Stamps, images, links and kinds of a newer version.
    Other,
}

impl KindGroup {
    /// The group of an annotation of `kind`.
    #[must_use]
    pub const fn of(kind: &StyleKind) -> Self {
        match kind {
            StyleKind::Highlight => Self::Highlight,
            StyleKind::Underline => Self::Underline,
            StyleKind::Strikeout => Self::Strikeout,
            StyleKind::Squiggly => Self::Squiggly,
            StyleKind::Note => Self::Note,
            StyleKind::Textbox => Self::Textbox,
            StyleKind::Rect
            | StyleKind::Ellipse
            | StyleKind::Line
            | StyleKind::Arrow
            | StyleKind::Polygon
            | StyleKind::Cloud => Self::Shape,
            StyleKind::Ink => Self::Ink,
            StyleKind::Bookmark => Self::Bookmark,
            _ => Self::Other,
        }
    }
}

/// Author of an annotation as the list names it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum AuthorKey {
    /// Created on this device, whatever name it carries.
    Own,
    /// Created on another device with an author name.
    Named(String),
    /// Created on another device without an author name.
    Unnamed,
}

impl AuthorKey {
    /// The author of an annotation: `own` if this device created it, else its name.
    #[must_use]
    pub fn of(own: bool, name: Option<&str>) -> Self {
        match name.map(str::trim).filter(|name| !name.is_empty()) {
            _ if own => Self::Own,
            Some(name) => Self::Named(name.to_owned()),
            None => Self::Unnamed,
        }
    }

    /// Order in the filter: own, names alphabetically, without name.
    fn rank(&self) -> (u8, String, String) {
        match self {
            Self::Own => (0, String::new(), String::new()),
            Self::Named(name) => (1, name.to_lowercase(), name.clone()),
            Self::Unnamed => (2, String::new(), String::new()),
        }
    }
}

/// One annotation in the list, as far as the filters look at it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListItem {
    pub id: ObjectId,
    pub group: KindGroup,
    /// Color as `#RRGGBB`; `None` for an annotation without one (a bookmark).
    pub color: Option<String>,
    pub tags: Vec<String>,
    pub author: AuthorKey,
}

impl From<&Markup> for ListItem {
    fn from(markup: &Markup) -> Self {
        Self {
            id: markup.id,
            group: KindGroup::of(&markup.kind),
            color: Some(markup.color.clone()),
            tags: markup.tags.clone(),
            author: AuthorKey::of(markup.own, markup.author.as_deref()),
        }
    }
}

impl From<&Bookmark> for ListItem {
    fn from(bookmark: &Bookmark) -> Self {
        Self {
            id: bookmark.id,
            group: KindGroup::Bookmark,
            color: None,
            tags: bookmark.tags.clone(),
            author: AuthorKey::of(bookmark.own, bookmark.author.as_deref()),
        }
    }
}

/// The chosen values of every filter; an empty list does not narrow.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ListFilter {
    pub groups: Vec<KindGroup>,
    /// Colors as `#RRGGBB`, in any case.
    pub colors: Vec<String>,
    pub tags: Vec<String>,
    pub authors: Vec<AuthorKey>,
}

impl ListFilter {
    /// Whether no filter is chosen.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
            && self.colors.is_empty()
            && self.tags.is_empty()
            && self.authors.is_empty()
    }

    fn admits(&self, item: &ListItem) -> bool {
        let group = self.groups.is_empty() || self.groups.contains(&item.group);
        let color = self.colors.is_empty()
            || item.color.as_deref().is_some_and(|color| {
                self.colors
                    .iter()
                    .any(|chosen| chosen.eq_ignore_ascii_case(color))
            });
        let tag = self.tags.is_empty() || item.tags.iter().any(|tag| self.tags.contains(tag));
        let author = self.authors.is_empty() || self.authors.contains(&item.author);
        group && color && tag && author
    }
}

/// One value of a filter and the number of annotations that have it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facet<T> {
    pub value: T,
    pub count: u32,
}

/// The values of every filter that occur, with their numbers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Facets {
    /// In the order of [`KindGroup`].
    pub groups: Vec<Facet<KindGroup>>,
    /// Colors in upper case: those of the palette in its order, then the others by value.
    pub colors: Vec<Facet<String>>,
    /// Alphabetically, regardless of case.
    pub tags: Vec<Facet<String>>,
    /// Own first, then names alphabetically, then without name.
    pub authors: Vec<Facet<AuthorKey>>,
}

/// What [`filter_list`] found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ListResult {
    /// The visible annotations, in the order handed in.
    pub visible: Vec<ObjectId>,
    pub facets: Facets,
}

/// Adds one to the number of `value`.
fn count<T: PartialEq>(facets: &mut Vec<Facet<T>>, value: T) {
    if let Some(facet) = facets.iter_mut().find(|facet| facet.value == value) {
        facet.count += 1;
    } else {
        facets.push(Facet { value, count: 1 });
    }
}

/// Filters `items` by `filter` and counts the values of every filter over all items.
/// `palette` are the colors of the library in their order, for the order of the colors.
#[must_use]
pub fn filter_list(items: &[ListItem], filter: &ListFilter, palette: &[String]) -> ListResult {
    let mut facets = Facets::default();
    for item in items {
        count(&mut facets.groups, item.group);
        if let Some(color) = &item.color {
            count(&mut facets.colors, color.to_ascii_uppercase());
        }
        let mut seen: Vec<&String> = Vec::new();
        for tag in &item.tags {
            if !seen.contains(&tag) {
                seen.push(tag);
                count(&mut facets.tags, tag.clone());
            }
        }
        count(&mut facets.authors, item.author.clone());
    }
    facets.groups.sort_by_key(|facet| facet.value);
    let place = |color: &str| {
        palette
            .iter()
            .position(|known| known.eq_ignore_ascii_case(color))
            .unwrap_or(usize::MAX)
    };
    facets.colors.sort_by(|a, b| {
        place(&a.value)
            .cmp(&place(&b.value))
            .then_with(|| a.value.cmp(&b.value))
    });
    facets.tags.sort_by(|a, b| {
        a.value
            .to_lowercase()
            .cmp(&b.value.to_lowercase())
            .then_with(|| a.value.cmp(&b.value))
    });
    facets.authors.sort_by_key(|facet| facet.value.rank());
    ListResult {
        visible: items
            .iter()
            .filter(|item| filter.admits(item))
            .map(|item| item.id)
            .collect(),
        facets,
    }
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;

    fn id(n: u128) -> ObjectId {
        ObjectId::from_uuid(Uuid::from_u128(n))
    }

    fn item(
        n: u128,
        group: KindGroup,
        color: Option<&str>,
        tags: &[&str],
        author: AuthorKey,
    ) -> ListItem {
        ListItem {
            id: id(n),
            group,
            color: color.map(Into::into),
            tags: tags.iter().map(|tag| (*tag).to_owned()).collect(),
            author,
        }
    }

    fn items() -> Vec<ListItem> {
        vec![
            item(
                1,
                KindGroup::Highlight,
                Some("#FFD60A"),
                &["klausur", "definition"],
                AuthorKey::Own,
            ),
            item(
                2,
                KindGroup::Highlight,
                Some("#30d158"),
                &["definition"],
                AuthorKey::Own,
            ),
            item(3, KindGroup::Note, Some("#ffd60a"), &[], AuthorKey::Unnamed),
            item(
                4,
                KindGroup::Ink,
                Some("#123456"),
                &["klausur"],
                AuthorKey::Named("Lea".into()),
            ),
            item(5, KindGroup::Bookmark, None, &["klausur"], AuthorKey::Own),
            item(
                6,
                KindGroup::Shape,
                Some("#0A84FF"),
                &[],
                AuthorKey::Named("anna".into()),
            ),
        ]
    }

    fn palette() -> Vec<String> {
        ["#FFD60A", "#30D158", "#0A84FF", "#FF453A"]
            .iter()
            .map(|color| (*color).to_owned())
            .collect()
    }

    fn visible(filter: &ListFilter) -> Vec<u128> {
        filter_list(&items(), filter, &palette())
            .visible
            .iter()
            .map(|id| id.as_uuid().as_u128())
            .collect()
    }

    #[test]
    fn filters_join_values_with_or_and_filters_with_and() {
        let cases: Vec<(&str, ListFilter, Vec<u128>)> = vec![
            ("none", ListFilter::default(), vec![1, 2, 3, 4, 5, 6]),
            (
                "kind",
                ListFilter {
                    groups: vec![KindGroup::Highlight, KindGroup::Bookmark],
                    ..ListFilter::default()
                },
                vec![1, 2, 5],
            ),
            (
                "color regardless of case, without color left out",
                ListFilter {
                    colors: vec!["#ffd60a".into()],
                    ..ListFilter::default()
                },
                vec![1, 3],
            ),
            (
                "tag or tag",
                ListFilter {
                    tags: vec!["definition".into(), "klausur".into()],
                    ..ListFilter::default()
                },
                vec![1, 2, 4, 5],
            ),
            (
                "color and tag",
                ListFilter {
                    colors: vec!["#FFD60A".into()],
                    tags: vec!["klausur".into()],
                    ..ListFilter::default()
                },
                vec![1],
            ),
            (
                "author",
                ListFilter {
                    authors: vec![AuthorKey::Unnamed, AuthorKey::Named("Lea".into())],
                    ..ListFilter::default()
                },
                vec![3, 4],
            ),
            (
                "nothing fits",
                ListFilter {
                    groups: vec![KindGroup::Note],
                    tags: vec!["klausur".into()],
                    ..ListFilter::default()
                },
                vec![],
            ),
        ];
        for (name, filter, expected) in cases {
            assert_eq!(visible(&filter), expected, "{name}");
        }
    }

    #[test]
    fn facets_count_over_all_in_a_fixed_order() {
        let filter = ListFilter {
            groups: vec![KindGroup::Note],
            ..ListFilter::default()
        };
        let facets = filter_list(&items(), &filter, &palette()).facets;
        let pairs = |facets: &[Facet<String>]| -> Vec<(String, u32)> {
            facets.iter().map(|f| (f.value.clone(), f.count)).collect()
        };
        assert_eq!(
            facets
                .groups
                .iter()
                .map(|f| (f.value, f.count))
                .collect::<Vec<_>>(),
            vec![
                (KindGroup::Highlight, 2),
                (KindGroup::Note, 1),
                (KindGroup::Shape, 1),
                (KindGroup::Ink, 1),
                (KindGroup::Bookmark, 1),
            ]
        );
        assert_eq!(
            pairs(&facets.colors),
            vec![
                ("#FFD60A".into(), 2),
                ("#30D158".into(), 1),
                ("#0A84FF".into(), 1),
                ("#123456".into(), 1),
            ]
        );
        assert_eq!(
            pairs(&facets.tags),
            vec![("definition".into(), 2), ("klausur".into(), 3)]
        );
        assert_eq!(
            facets
                .authors
                .iter()
                .map(|f| (f.value.clone(), f.count))
                .collect::<Vec<_>>(),
            vec![
                (AuthorKey::Own, 3),
                (AuthorKey::Named("anna".into()), 1),
                (AuthorKey::Named("Lea".into()), 1),
                (AuthorKey::Unnamed, 1),
            ]
        );
    }

    #[test]
    fn authors_and_groups_of_annotations() {
        assert_eq!(AuthorKey::of(true, Some("Frank")), AuthorKey::Own);
        assert_eq!(
            AuthorKey::of(false, Some(" Lea ")),
            AuthorKey::Named("Lea".into())
        );
        assert_eq!(AuthorKey::of(false, Some("  ")), AuthorKey::Unnamed);
        assert_eq!(AuthorKey::of(false, None), AuthorKey::Unnamed);
        assert_eq!(KindGroup::of(&StyleKind::Arrow), KindGroup::Shape);
        assert_eq!(KindGroup::of(&StyleKind::Stamp), KindGroup::Other);
        assert_eq!(KindGroup::of(&StyleKind::Bookmark), KindGroup::Bookmark);
        assert!(ListFilter::default().is_empty());
    }

    #[test]
    fn a_tag_twice_on_one_item_counts_once() {
        let items = vec![item(
            1,
            KindGroup::Highlight,
            Some("#FFD60A"),
            &["a", "a"],
            AuthorKey::Own,
        )];
        let facets = filter_list(&items, &ListFilter::default(), &[]).facets;
        assert_eq!(facets.tags[0].count, 1);
    }
}
