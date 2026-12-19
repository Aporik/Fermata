use super::super::fixture::{Db, Link};
use super::*;

fn work(id: Uuid, title: &str) -> SongLink {
    SongLink {
        kind: SongKind::Work,
        id: id.to_string(),
        title: title.into(),
        artist: "Stored".into(),
        recording: None,
    }
}

#[test]
fn links_follow_redirects_through_the_layers_and_stop_at_a_cycle() {
    let mut db = Db::new();
    let kumo = db.artist("Kumo", &[]);
    let sora = db.work("Sora", &[]);
    let recording = db.simple(
        "Sora (TV size)",
        (kumo, "Kumo feat. Ame"),
        &[Link::of(sora)],
    );
    let [a, b, c, d, old] = std::array::from_fn(|_| Uuid::new_v4());
    db.redirect(Entity::Work, a, b);
    db.redirect(Entity::Work, b, sora);
    db.redirect(Entity::Work, c, d);
    db.redirect(Entity::Work, d, c);
    db.redirect(Entity::Recording, old, recording);
    // Kinds stay apart.
    db.redirect(Entity::Artist, sora, a);
    let (_dir, installed) = db.install();
    let users = UserSongs::default();
    let layers = Layers(vec![&users, &installed]);

    let chained = resolve(&layers, &work(a, "Old")).unwrap();
    assert_eq!(
        (chained.id, chained.title),
        (sora.to_string(), "Sora".into())
    );
    // A broken catalog's cycle keeps the stored link.
    assert_eq!(resolve(&layers, &work(c, "Loop")).unwrap(), work(c, "Loop"));
    let current = work(sora, "Stored");
    assert_eq!(resolve(&layers, &current).unwrap(), current);
    let moved = resolve(
        &layers,
        &SongLink {
            recording: Some(old),
            ..work(sora, "Stored")
        },
    )
    .unwrap();
    assert_eq!(
        (moved.recording, moved.title, moved.artist),
        (Some(recording), "Stored".into(), "Kumo feat. Ame".into())
    );
}
