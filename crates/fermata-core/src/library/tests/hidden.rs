use super::*;

#[test]
fn a_hidden_item_leaves_every_list_but_its_own() {
    let mut fixture = library();
    let title = fixture.search("piano", LibraryFilter::Saved).items[0]
        .title
        .clone();
    let item = id_of(&fixture, &title);
    edit(&mut fixture, &title, |work| work.hidden = true);
    for filter in [
        LibraryFilter::All,
        LibraryFilter::Saved,
        LibraryFilter::MetadataOnly,
    ] {
        assert!(!fixture.titles("", filter).contains(&title));
    }
    assert_eq!(fixture.titles("piano", LibraryFilter::Hidden), [title]);
    assert_eq!(
        fixture.search("piano", LibraryFilter::All).counts,
        LibraryCounts {
            all: 1,
            saved: 0,
            metadata_only: 1,
            hidden: 1,
        }
    );
    // A list of the person's still finds it.
    let found = items(&fixture.workspace, &[item]).unwrap();
    assert_eq!(found.len(), 1);
}
