//! One Windows notification for each batch of new items that polling finds.

use fermata_core::archive::{Archive, ItemId};
use fermata_core::diagnostics::{Event, Notify};
use tauri::AppHandle;
use tauri_plugin_notification::NotificationExt;

use crate::diagnostics;

/// Items a notification names before it only counts the rest.
const NAMED: usize = 3;

/// Shows one notification for `found`, the new items of one poll or one sweep.
pub fn announce(app: &AppHandle, archive: &Archive, found: &[ItemId]) {
    let catalog = archive.catalog();
    let rows: Vec<_> = found
        .iter()
        .filter(|id| !catalog.is_hidden(**id))
        .filter_map(|id| {
            let entry = catalog.items.get(id)?;
            let channel = catalog.channels.get(&entry.owner)?;
            Some((channel.record.name.as_str(), entry.record.title.as_str()))
        })
        .collect();
    let Some((title, body)) = notice(&rows) else {
        return;
    };
    match app.notification().builder().title(title).body(body).show() {
        Ok(()) => diagnostics::emit(Event::Notify(Notify { items: rows.len() })),
        Err(error) => eprintln!("notification: {error}"),
    }
}

/// The title and body for new items given as `(channel, title)`, or `None` for no items.
fn notice(rows: &[(&str, &str)]) -> Option<(String, String)> {
    let title = match rows.len() {
        0 => return None,
        1 => "새 항목".to_owned(),
        n => format!("새 항목 {n}개"),
    };
    let mut lines: Vec<_> = rows
        .iter()
        .take(NAMED)
        .map(|(channel, title)| format!("{channel} · {title}"))
        .collect();
    if rows.len() > NAMED {
        lines.push(format!("외 {}개", rows.len() - NAMED));
    }
    Some((title, lines.join("\n")))
}

#[cfg(test)]
mod tests {
    use super::notice;

    #[test]
    fn one_notice_names_the_first_items_and_counts_the_rest() {
        assert_eq!(notice(&[]), None);
        assert_eq!(
            notice(&[("Channel", "Upload")]),
            Some(("새 항목".into(), "Channel · Upload".into()))
        );
        let rows = [("A", "1"), ("A", "2"), ("B", "3"), ("B", "4"), ("B", "5")];
        assert_eq!(
            notice(&rows),
            Some(("새 항목 5개".into(), "A · 1\nA · 2\nB · 3\n외 2개".into()))
        );
    }
}
