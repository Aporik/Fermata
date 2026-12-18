use super::post::{Image, PostAttachment};
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PostEntry {
    pub owner: ChannelId,
    pub folder: String,
    pub record: Post,
    /// Oldest first, excluding the current record.
    pub history: Vec<Post>,
    pub missing: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlaylistEntry {
    pub folder: String,
    pub record: Playlist,
}

fn images(attachments: &[PostAttachment]) -> Vec<&Image> {
    let mut found = Vec::new();
    for attachment in attachments {
        match attachment {
            PostAttachment::Image(image) => found.push(image),
            PostAttachment::Poll { choices, .. } => {
                found.extend(choices.iter().filter_map(|c| c.image.as_ref()))
            }
            PostAttachment::Repost(original) => found.extend(images(&original.attachments)),
            _ => {}
        }
    }
    found
}

fn files(post: &Post) -> BTreeSet<&str> {
    images(&post.attachments)
        .into_iter()
        .filter_map(|i| i.file.as_deref())
        .collect()
}

impl PostEntry {
    pub(super) fn scan(
        root: &Path,
        owner: ChannelId,
        folder: String,
        record: Post,
        problems: &mut Vec<Problem>,
    ) -> Self {
        let dir = root.join(&folder);
        let mut history = Vec::new();
        let revisions = dir.join(Post::HISTORY);
        let names = match scan::file_names(&revisions) {
            Ok(names) => names,
            Err(error) => {
                if error.kind() != ErrorKind::NotFound {
                    problems.push(Problem::new(
                        ProblemKind::Unreadable(error.to_string()),
                        &format!("{folder}/history"),
                    ));
                }
                BTreeSet::new()
            }
        };
        let mut numbered: Vec<_> = names
            .iter()
            .filter_map(|name| Some((name.strip_suffix(".json")?.parse::<u32>().ok()?, name)))
            .collect();
        numbered.sort_unstable();
        for (_, name) in numbered {
            let path = format!("{folder}/history/{name}");
            match read_record_at::<Post>(root.join(&path), record.id()) {
                Ok(Some((_, old))) if old.source() == record.source() => history.push(old),
                Ok(_) => problems.push(Problem::new(
                    ProblemKind::InvalidRecord("wrong post identity".into()),
                    &path,
                )),
                Err(Error::Io { source, .. }) => problems.push(Problem::new(
                    ProblemKind::Unreadable(source.to_string()),
                    &path,
                )),
                Err(error) => problems.push(Problem::new(
                    ProblemKind::InvalidRecord(error.to_string()),
                    &path,
                )),
            }
        }
        // An interrupted edit may already have published the current record in history.
        if history.last() == Some(&record) {
            history.pop();
        }
        let mut missing = Vec::new();
        match scan::file_names(&dir) {
            Ok(names) => {
                let listed: BTreeSet<_> = history.iter().chain([&record]).flat_map(files).collect();
                for file in &listed {
                    if !names.contains(*file) {
                        missing.push((*file).to_owned());
                        problems.push(Problem::new(
                            ProblemKind::MissingAttachment((*file).to_owned()),
                            &folder,
                        ));
                    }
                }
                for name in names {
                    if post::is_valid_image_name(&name) && !listed.contains(name.as_str()) {
                        problems.push(Problem::new(ProblemKind::UnlistedMedia(name), &folder));
                    }
                }
            }
            Err(error) => problems.push(Problem::new(
                ProblemKind::Unreadable(error.to_string()),
                &folder,
            )),
        }
        Self {
            owner,
            folder,
            record,
            history,
            missing,
        }
    }
}

fn base(url: &str) -> &str {
    let start = url.rfind('/').map_or(0, |n| n + 1);
    url[start..].find('=').map_or(url, |n| &url[..start + n])
}

fn retain_images(attachments: &mut [PostAttachment], saved: &BTreeMap<&str, &str>) {
    let retain = |image: &mut Image| {
        if image.file.is_none()
            && let Some(file) = saved.get(base(&image.url))
        {
            image.file = Some((*file).to_owned());
        }
    };
    for attachment in attachments {
        match attachment {
            PostAttachment::Image(image) => retain(image),
            PostAttachment::Poll { choices, .. } => choices
                .iter_mut()
                .filter_map(|c| c.image.as_mut())
                .for_each(retain),
            PostAttachment::Repost(original) => retain_images(&mut original.attachments, saved),
            _ => {}
        }
    }
}

fn same_image(a: &Image, b: &Image) -> bool {
    match (&a.file, &b.file) {
        (Some(x), Some(y)) => x == y,
        _ => base(&a.url) == base(&b.url),
    }
}

fn same_attachments(old: &[PostAttachment], new: &[PostAttachment]) -> bool {
    use PostAttachment::*;
    old.len() == new.len()
        && old.iter().zip(new).all(|(a, b)| match (a, b) {
            (Image(a), Image(b)) => same_image(a, b),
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
            ) => {
                x == y
                    && a.len() == b.len()
                    && a.iter().zip(b).all(|(a, b)| {
                        a.text == b.text
                            && match (&a.image, &b.image) {
                                (Some(x), Some(y)) => same_image(x, y),
                                (None, None) => true,
                                _ => false,
                            }
                    })
            }
            (Repost(a), Repost(b)) => {
                a.post == b.post
                    && a.body == b.body
                    && same_attachments(&a.attachments, &b.attachments)
            }
            (Video { video: a, .. }, Video { video: b, .. }) => {
                a.is_none() || b.is_none() || a == b
            }
            _ => a == b,
        })
}

impl Archive {
    /// Each payload must be named by the post. Already published images need no payload.
    pub fn save_post(
        &mut self,
        owner: ChannelId,
        post: &Post,
        payloads: &[&[u8]],
        workspace: &mut Workspace,
    ) -> Result<Saved> {
        self.verify_root()?;
        let id = post.id();
        let current = self.catalog.posts.get(&id);
        if self.catalog.unresolved_posts.contains(&id)
            || current.is_some_and(|e| e.owner != owner)
            || self
                .catalog
                .post_by_source(post.source())
                .is_some_and(|other| other != id)
        {
            return Err(Error::PostConflict(id));
        }
        let channel = self
            .catalog
            .channels
            .get(&owner)
            .ok_or(Error::UnknownChannel(owner))?;
        let parent = self.root.join(&channel.folder);
        if read_record::<Channel>(&parent, owner)?.is_none() {
            return Err(Error::Changed(parent));
        }
        let folder = current.map_or_else(
            || format!("{}/posts/{id}", channel.folder),
            |e| e.folder.clone(),
        );
        let dir = self.root.join(&folder);
        let mut record = post.clone();
        let previous = read_record::<Post>(&dir, id)?;
        if previous.as_ref().map(|(_, p)| p) != current.map(|e| &e.record) {
            return Err(Error::Changed(dir));
        }
        let mut revision = None;
        if let Some((bytes, old)) = previous {
            if old.source() != post.source() || old.observed > post.observed {
                return Err(Error::PostConflict(id));
            }
            record.discovered = old.discovered;
            let saved = images(&old.attachments)
                .into_iter()
                .filter_map(|i| Some((base(&i.url), i.file.as_deref()?)))
                .collect();
            retain_images(&mut record.attachments, &saved);
            if let Some(date) = old.published.as_ref()
                && record.published.as_ref().is_none_or(|d| {
                    !matches!(d, Published::Exact { .. }) && d.precision() <= date.precision()
                })
            {
                record.published = old.published.clone();
            }
            if old.body != record.body || !same_attachments(&old.attachments, &record.attachments) {
                revision = Some(bytes);
            }
        }
        record.validate().map_err(|source| Error::InvalidRecord {
            path: dir.join(Post::FILE),
            source,
        })?;
        ensure_dir(&parent.join("posts"))?;
        ensure_dir(&dir)?;
        self.reached(Step::Folder)?;
        self.save_images(&dir, &record, payloads)?;
        let edited = revision.is_some();
        if current.is_none_or(|e| e.record != record) {
            self.publish_record(&dir, &record, revision)?;
        }
        let mut history = current
            .map(|entry| entry.history.clone())
            .unwrap_or_default();
        if edited && let Some(entry) = current {
            history.push(entry.record.clone());
        }
        let missing = current
            .into_iter()
            .flat_map(|e| &e.missing)
            .filter(|name| !dir.join(name).is_file())
            .cloned()
            .collect();
        let entry = PostEntry {
            owner,
            folder,
            record,
            history,
            missing,
        };
        self.catalog.post_sources.insert(post.source().clone(), id);
        self.catalog.posts.insert(id, entry);
        Ok(self.index(workspace, |w, a| w.save_post(a.id, &a.catalog.posts[&id])))
    }

    fn save_images(&self, dir: &Path, post: &Post, payloads: &[&[u8]]) -> Result<()> {
        let listed = files(post);
        let mut pending = BTreeMap::new();
        for &bytes in payloads {
            let name = image_name(bytes);
            if !listed.contains(name.as_str())
                || pending
                    .insert(name.clone(), bytes)
                    .is_some_and(|old| old != bytes)
            {
                return Err(Error::Changed(dir.join(name)));
            }
        }
        for name in listed {
            let target = dir.join(name);
            if target.is_file() {
                if let Some(bytes) = pending.remove(name)
                    && fs::read(&target).at(&target)? != bytes
                {
                    return Err(Error::Changed(target));
                }
            } else if !pending.contains_key(name) {
                return Err(Error::Changed(target));
            }
        }
        for (i, (name, bytes)) in pending.into_iter().enumerate() {
            let staging = self.root.join(STAGING);
            ensure_dir(&staging)?;
            let tmp = Uuid::new_v4().to_string();
            let _hold = self.holds.hold(vec![tmp.clone()]);
            let path = staging.join(tmp);
            write_synced(&path, bytes)?;
            self.reached(Step::ImageStaged(i))?;
            publish_staged(&path, &dir.join(name))?;
            self.reached(Step::Image(i))?;
        }
        Ok(())
    }

    pub fn save_playlist(&mut self, record: &Playlist, workspace: &mut Workspace) -> Result<Saved> {
        self.verify_root()?;
        let id = record.id();
        let current = self.catalog.playlists.get(&id);
        if self.catalog.unresolved_playlists.contains(&id)
            || self
                .catalog
                .playlist_by_source(record.source())
                .is_some_and(|other| other != id)
        {
            return Err(Error::PlaylistConflict(id));
        }
        let folder = current.map_or_else(
            || format!("playlists/{}", named_folder(&record.name, id)),
            |e| e.folder.clone(),
        );
        let dir = self.root.join(&folder);
        record.validate().map_err(|source| Error::InvalidRecord {
            path: dir.join(Playlist::FILE),
            source,
        })?;
        let old = read_record::<Playlist>(&dir, id)?;
        if old.as_ref().map(|(_, r)| r) != current.map(|e| &e.record)
            || current.is_some_and(|e| {
                e.record.source() != record.source() || e.record.observed() > record.observed()
            })
        {
            return Err(Error::Changed(dir));
        }
        ensure_dir(&self.root.join("playlists"))?;
        ensure_dir(&dir)?;
        self.reached(Step::Folder)?;
        if current.is_none_or(|e| e.record != *record) {
            self.publish_record(&dir, record, None)?;
        }
        self.catalog
            .playlist_sources
            .insert(record.source().clone(), id);
        self.catalog.playlists.insert(
            id,
            PlaylistEntry {
                folder,
                record: record.clone(),
            },
        );
        Ok(self.index(workspace, |w, a| {
            w.save_playlist(a.id, &a.catalog.playlists[&id])
        }))
    }
}
