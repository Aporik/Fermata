//! Converts parsed YouTube community posts into Archive records and inspects image attachments.

use std::collections::HashMap;

use serde_json::json;

use super::{Attachment, without_size};
use crate::archive::post::{
    Choice, Image as ArchiveImage, Link, Original, PollKind, Post as ArchivePost, PostAttachment,
    Run as ArchiveRun,
};

pub(super) fn convert_run(run: &super::Run) -> ArchiveRun {
    let non_empty = |value: &Option<String>| {
        value
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    let link = non_empty(&run.video)
        .map(|video| Link::Video { video })
        .or_else(|| non_empty(&run.channel).map(|channel| Link::Channel { channel }))
        .or_else(|| non_empty(&run.hashtag).map(|hashtag| Link::Hashtag { hashtag }))
        .or_else(|| non_empty(&run.playlist).map(|playlist| Link::Playlist { playlist }))
        .or_else(|| non_empty(&run.url).map(|url| Link::Site { url }));
    ArchiveRun {
        text: run.text.clone(),
        bold: run.bold,
        italic: run.italics,
        link,
    }
}

pub(super) fn convert_attachments(
    attachment: Option<&Attachment>,
    allow_repost: bool,
) -> Vec<PostAttachment> {
    let Some(attachment) = attachment else {
        return Vec::new();
    };
    match attachment {
        Attachment::Images(images) => images
            .iter()
            .filter(|image| !image.url.is_empty())
            .map(|image| {
                PostAttachment::Image(ArchiveImage {
                    url: image.url.clone(),
                    file: None,
                })
            })
            .collect(),
        Attachment::Video { id, title } => {
            let video = id.as_deref().filter(|s| !s.is_empty()).map(str::to_owned);
            let title = (!title.is_empty()).then(|| title.clone());
            if video.is_some() || title.is_some() {
                vec![PostAttachment::Video { video, title }]
            } else {
                vec![PostAttachment::Unknown {
                    kind: "videoRenderer".into(),
                    raw: json!({}),
                }]
            }
        }
        Attachment::Poll {
            kind,
            choices,
            total_votes,
        } => {
            if choices.is_empty() {
                return vec![PostAttachment::Unknown {
                    kind: "pollRenderer".into(),
                    raw: json!({}),
                }];
            }
            vec![PostAttachment::Poll {
                kind: match kind {
                    super::PollKind::Text => PollKind::Text,
                    super::PollKind::Image => PollKind::Image,
                },
                choices: choices
                    .iter()
                    .map(|choice| Choice {
                        text: choice.text.clone(),
                        image: choice
                            .image
                            .as_ref()
                            .filter(|i| !i.url.is_empty())
                            .map(|i| ArchiveImage {
                                url: i.url.clone(),
                                file: None,
                            }),
                        percentage: choice
                            .percentage
                            .as_deref()
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned),
                    })
                    .collect(),
                total: total_votes
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
            }]
        }
        Attachment::Quiz { raw, .. } => vec![PostAttachment::Unknown {
            kind: "quizRenderer".into(),
            raw: raw.clone(),
        }],
        Attachment::Playlist { raw, .. } => vec![PostAttachment::Unknown {
            kind: "playlistRenderer".into(),
            raw: raw.clone(),
        }],
        Attachment::Repost(original) if allow_repost => {
            vec![PostAttachment::Repost(Original {
                post: original.id.clone(),
                author: original
                    .author
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
                name: original
                    .author_name
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
                body: original.body.iter().map(convert_run).collect(),
                attachments: convert_attachments(original.attachment.as_ref(), false),
                published: original.published.clone(),
            })]
        }
        Attachment::Repost(original) => vec![PostAttachment::Unknown {
            kind: "sharedPostRenderer".into(),
            raw: json!({ "postId": original.id }),
        }],
        Attachment::Unknown { kind, content } => vec![PostAttachment::Unknown {
            kind: if kind.is_empty() {
                "unknown".into()
            } else {
                kind.clone()
            },
            raw: content.clone(),
        }],
    }
}

/// Keeps the previously saved raw JSON of an `Unknown` attachment (including `quizRenderer` and
/// `playlistRenderer`) when its content did not count as an edit, so `Archive::save_post` does
/// not write a history revision on count or token churn.
pub(super) fn stabilize_unknowns(new: &mut [PostAttachment], old: &[PostAttachment]) {
    if new.len() != old.len() {
        return;
    }
    for (new_att, old_att) in new.iter_mut().zip(old) {
        match (new_att, old_att) {
            (
                PostAttachment::Unknown {
                    kind: new_kind,
                    raw: new_raw,
                },
                PostAttachment::Unknown {
                    kind: old_kind,
                    raw: old_raw,
                },
            ) if new_kind == old_kind => {
                let parsed_old = super::attachment(old_raw);
                let parsed_new = super::attachment(new_raw);
                if !super::attachment_edited(&parsed_old, &parsed_new) {
                    new_raw.clone_from(old_raw);
                }
            }
            (PostAttachment::Repost(new_orig), PostAttachment::Repost(old_orig))
                if new_orig.post == old_orig.post =>
            {
                stabilize_unknowns(&mut new_orig.attachments, &old_orig.attachments);
            }
            _ => {}
        }
    }
}

/// Reuses an on-disk image file saved in an earlier history revision when a removed image URL is
/// later re-added to the post.
pub(super) fn reuse_history_images(
    attachments: &mut [PostAttachment],
    history: &[ArchivePost],
    missing: &[String],
) {
    if history.is_empty() {
        return;
    }
    let mut saved: HashMap<String, String> = HashMap::new();
    for revision in history.iter().rev() {
        collect_present_images(&revision.attachments, missing, &mut saved);
    }
    if saved.is_empty() {
        return;
    }
    apply_saved_images(attachments, &saved);
}

fn collect_present_images(
    attachments: &[PostAttachment],
    missing: &[String],
    saved: &mut HashMap<String, String>,
) {
    let record = |image: &ArchiveImage, saved: &mut HashMap<String, String>| {
        if let Some(file) = &image.file
            && !missing.iter().any(|m| m == file)
        {
            saved
                .entry(without_size(&image.url).to_owned())
                .or_insert_with(|| file.clone());
        }
    };
    for attachment in attachments {
        match attachment {
            PostAttachment::Image(image) => record(image, saved),
            PostAttachment::Poll { choices, .. } => {
                for image in choices.iter().filter_map(|c| c.image.as_ref()) {
                    record(image, saved);
                }
            }
            PostAttachment::Repost(original) => {
                collect_present_images(&original.attachments, missing, saved);
            }
            _ => {}
        }
    }
}

fn apply_saved_images(attachments: &mut [PostAttachment], saved: &HashMap<String, String>) {
    let retain = |image: &mut ArchiveImage| {
        if image.file.is_none()
            && let Some(file) = saved.get(without_size(&image.url))
        {
            image.file = Some(file.clone());
        }
    };
    for attachment in attachments {
        match attachment {
            PostAttachment::Image(image) => retain(image),
            PostAttachment::Poll { choices, .. } => {
                for image in choices.iter_mut().filter_map(|c| c.image.as_mut()) {
                    retain(image);
                }
            }
            PostAttachment::Repost(original) => {
                apply_saved_images(&mut original.attachments, saved);
            }
            _ => {}
        }
    }
}

fn same_choice_structure(a: &[Choice], b: &[Choice]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| x.text == y.text && x.image.is_some() == y.image.is_some())
}

pub(super) fn same_structure_ignoring_images(
    old: &[PostAttachment],
    new: &[PostAttachment],
) -> bool {
    use PostAttachment::*;
    old.len() == new.len()
        && old.iter().zip(new).all(|(a, b)| match (a, b) {
            (Image(_), Image(_)) => true,
            (
                Poll {
                    kind: x,
                    choices: a,
                    ..
                },
                Poll {
                    kind: y,
                    choices: b,
                    ..
                },
            ) => x == y && same_choice_structure(a, b),
            (Repost(a), Repost(b)) => {
                a.post == b.post
                    && a.body == b.body
                    && same_structure_ignoring_images(&a.attachments, &b.attachments)
            }
            (Video { video: a, .. }, Video { video: b, .. }) => {
                a.is_none() || b.is_none() || a == b
            }
            _ => a == b,
        })
}

pub(super) fn has_replaced_image_url(old: &[PostAttachment], new: &[PostAttachment]) -> bool {
    use PostAttachment::*;
    old.iter().zip(new).any(|(a, b)| match (a, b) {
        (Image(a), Image(b)) => {
            a.file.is_some() && b.file.is_none() && without_size(&a.url) != without_size(&b.url)
        }
        (Poll { choices: a, .. }, Poll { choices: b, .. }) => a.iter().zip(b).any(|(x, y)| {
            matches!(
                (&x.image, &y.image),
                (Some(xi), Some(yi))
                    if xi.file.is_some()
                        && yi.file.is_none()
                        && without_size(&xi.url) != without_size(&yi.url)
            )
        }),
        (Repost(a), Repost(b)) => has_replaced_image_url(&a.attachments, &b.attachments),
        _ => false,
    })
}

/// Reports whether any corresponding image slot fetched bytes with a different content hash.
pub(super) fn has_different_image_bytes(old: &[PostAttachment], new: &[PostAttachment]) -> bool {
    use PostAttachment::*;
    old.iter().zip(new).any(|(a, b)| match (a, b) {
        (Image(a), Image(b)) => {
            matches!((&a.file, &b.file), (Some(old_file), Some(new_file)) if old_file != new_file)
        }
        (Poll { choices: a, .. }, Poll { choices: b, .. }) => a.iter().zip(b).any(|(x, y)| {
            matches!(
                (&x.image, &y.image),
                (Some(xi), Some(yi))
                    if matches!(
                        (&xi.file, &yi.file),
                        (Some(old_file), Some(new_file)) if old_file != new_file
                    )
            )
        }),
        (Repost(a), Repost(b)) => has_different_image_bytes(&a.attachments, &b.attachments),
        _ => false,
    })
}

pub(super) fn pending_images(attachments: &[PostAttachment]) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for attachment in attachments {
        match attachment {
            PostAttachment::Image(image) if image.file.is_none() => {
                found.push((without_size(&image.url).to_owned(), image.url.clone()));
            }
            PostAttachment::Poll { choices, .. } => {
                for image in choices.iter().filter_map(|c| c.image.as_ref()) {
                    if image.file.is_none() {
                        found.push((without_size(&image.url).to_owned(), image.url.clone()));
                    }
                }
            }
            PostAttachment::Repost(original) => {
                found.extend(pending_images(&original.attachments));
            }
            _ => {}
        }
    }
    found
}

pub(super) fn find_pending_url(attachments: &[PostAttachment], url_base: &str) -> Option<String> {
    pending_images(attachments)
        .into_iter()
        .find(|(base, _)| base == url_base)
        .map(|(_, url)| url)
}

pub(super) fn has_pending_image(attachments: &[PostAttachment], url_base: &str) -> bool {
    find_pending_url(attachments, url_base).is_some()
}

pub(super) fn set_image_file(
    attachments: &mut [PostAttachment],
    url_base: &str,
    file: &str,
) -> bool {
    let mut changed = false;
    for attachment in attachments {
        match attachment {
            PostAttachment::Image(image) => {
                if image.file.is_none() && without_size(&image.url) == url_base {
                    image.file = Some(file.to_owned());
                    changed = true;
                }
            }
            PostAttachment::Poll { choices, .. } => {
                for image in choices.iter_mut().filter_map(|c| c.image.as_mut()) {
                    if image.file.is_none() && without_size(&image.url) == url_base {
                        image.file = Some(file.to_owned());
                        changed = true;
                    }
                }
            }
            PostAttachment::Repost(original) => {
                changed |= set_image_file(&mut original.attachments, url_base, file);
            }
            _ => {}
        }
    }
    changed
}
